//! `@skate.image`: reading a picture, resizing it, writing it back out.
//!
//! An `Image` is `opaque(ImagePixels)`: a record of its size, whether
//! any pixel is see-through, and its pixels as RGBA `bytes`, upright and
//! with nothing else of the file kept. The pixels are an ordinary value,
//! so the run's memory limit counts them; each native checks the room
//! it is about to take before taking it, and reads the deadline between
//! stages, since a native isn't interrupted. A decoder reads the
//! deadline too, each time it reads more of the file, so a picture made
//! to be slow to decode stops when the request's time is up.
//!
//! Decoders read bytes from strangers. The size is checked from the
//! header before any pixel buffer exists, and a decoder's panic (the
//! `image` crate says many decoders may panic on malicious input) is
//! caught and reported as a damaged picture, not a trap.

use std::io::{BufRead, Cursor, Read, Seek, SeekFrom};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Instant;

use fast_image_resize::images::Image as FirImage;
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use image::{
    DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageFormat, ImageReader,
};
use skate_vm::{Args, Trap, TrapKind, Value, Vm};

use crate::Natives;

pub(crate) const NATIVES: Natives = &[
    ("@skate.image.Image.parse", parse),
    ("@skate.image.Image.resize", resize),
    ("@skate.image.Image.toJpeg", to_jpeg),
    ("@skate.image.Image.toPng", to_png),
];

/// The widest or tallest picture read or made: the most a JPEG's header
/// can hold (its frame header keeps each side in 16 bits, as GIF's
/// does). A PNG's sides take 31 bits and an animated WebP's canvas 24,
/// so what this refuses is a PNG or WebP no JPEG could hold. Holding
/// every `Image` to it keeps [`to_jpeg`] from failing: an upload can't
/// make a picture that can be read but not written. The number of
/// pixels, `maxPixels`, is the limit that counts; this one is checked
/// by Skate, with its own message, before a decoder sees the pixels.
const MAX_SIDE: u32 = 65_535;

/// Pixels as `parse` holds them: RGBA, four bytes each.
const CHANNELS: usize = 4;

fn wrong(what: &str) -> Trap {
    Trap::new(TrapKind::Internal, format!("`@skate.image`: {what}"))
}

fn panic(message: impl Into<String>) -> Trap {
    Trap::new(TrapKind::Panic, message.into())
}

fn invalid(vm: &Vm<'_>, problem: &str, reason: String) -> Value {
    let error = vm.std_record(
        "InvalidImage",
        &[
            ("problem", Value::str(problem)),
            ("reason", Value::str(reason)),
        ],
    );
    Value::failure(error, Vec::new())
}

/// A picture as the VM holds it.
struct Pixels {
    width: u32,
    height: u32,
    has_alpha: bool,
    rgba: Vec<u8>,
}

fn pixels_value(vm: &Vm<'_>, pixels: Pixels) -> Value {
    vm.std_record(
        "ImagePixels",
        &[
            ("storedWidth", Value::Int(i64::from(pixels.width))),
            ("storedHeight", Value::Int(i64::from(pixels.height))),
            ("storedHasAlpha", Value::Bool(pixels.has_alpha)),
            ("pixels", Value::bytes(pixels.rgba)),
        ],
    )
}

fn read_pixels(vm: &Vm<'_>, image: &Value) -> Result<Pixels, Trap> {
    let width =
        u32::try_from(vm.field(image, "storedWidth").as_int()).map_err(|_| wrong("a width"))?;
    let height =
        u32::try_from(vm.field(image, "storedHeight").as_int()).map_err(|_| wrong("a height"))?;
    let has_alpha = matches!(vm.field(image, "storedHasAlpha"), Value::Bool(true));
    let Value::Bytes(rgba) = vm.field(image, "pixels") else {
        return Err(wrong("an image without pixels"));
    };
    Ok(Pixels {
        width,
        height,
        has_alpha,
        rgba: rgba.to_vec(),
    })
}

/// What a picture's first bytes say it is, for a format we don't read:
/// named in the reason, so the person knows what to send instead.
fn unsupported_name(data: &[u8]) -> Option<&'static str> {
    let brand = data.get(4..12)?;
    match brand {
        b"ftypheic" | b"ftypheix" | b"ftypmif1" | b"ftypmsf1" | b"ftyphevc" => Some("HEIC"),
        b"ftypavif" | b"ftypavis" => Some("AVIF"),
        _ => None,
    }
}

/// `Image.parse(data, maxPixels)`.
fn parse(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Bytes(data) = vm.arg(args, 0).clone() else {
        return Err(wrong("`parse` without bytes"));
    };
    let max_pixels = vm.arg(args, 1).as_int();
    if max_pixels < 1 {
        return Err(panic(format!(
            "`maxPixels` is {max_pixels}: it has to be at least 1"
        )));
    }
    vm.check_limits()?;
    let source = Deadlined {
        inner: Cursor::new(&data[..]),
        deadline: vm.deadline(),
    };
    let reader = match ImageReader::new(source).with_guessed_format() {
        Ok(reader) => reader,
        Err(error) => return Ok(invalid(vm, "damaged", error.to_string())),
    };
    let format = reader.format();
    let readable = matches!(
        format,
        Some(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP | ImageFormat::Gif)
    );
    if !readable {
        let reason = match (format, unsupported_name(&data)) {
            (_, Some(name)) => {
                format!("Skate doesn't read {name} yet: send a JPEG, PNG, WebP, or GIF")
            }
            (Some(other), None) => format!(
                "Skate doesn't read {}: send a JPEG, PNG, WebP, or GIF",
                format_name(other)
            ),
            (None, None) => {
                "these bytes aren't a picture Skate recognises: send a JPEG, PNG, WebP, or GIF"
                    .to_string()
            }
        };
        return Ok(invalid(vm, "unsupported", reason));
    }
    // Everything from here reads the stranger's bytes: a decoder that
    // panics is a damaged picture, not a trap.
    let room = vm.room_left();
    let decoded = catch_unwind(AssertUnwindSafe(|| decode(reader, max_pixels, room)));
    let pixels = match decoded {
        Ok(Ok(Decoded::Pixels(pixels))) => pixels,
        Ok(Ok(Decoded::TooLarge(reason))) => return Ok(invalid(vm, "tooLarge", reason)),
        Ok(Ok(Decoded::Room(bytes))) => {
            vm.room_for(bytes)?;
            return Err(wrong("room was refused and then found"));
        }
        Ok(Err(reason)) => {
            // A decoder stopped by the deadline says its read failed:
            // the request's time is up, not the picture broken.
            vm.check_limits()?;
            return Ok(invalid(vm, "damaged", reason));
        }
        Err(_) => {
            return Ok(invalid(
                vm,
                "damaged",
                "the picture's data is broken: the decoder couldn't read it".to_string(),
            ));
        }
    };
    vm.check_limits()?;
    Ok(pixels_value(vm, pixels))
}

enum Decoded {
    Pixels(Pixels),
    TooLarge(String),
    /// Fits `maxPixels` but not the run's memory: the caller traps.
    Room(usize),
}

/// The picture's pixels, refused from the header when there are more
/// than `max_pixels` of them, or more bytes than `room`, the memory the
/// run has left.
fn decode(
    reader: ImageReader<Deadlined<'_>>,
    max_pixels: i64,
    room: usize,
) -> Result<Decoded, String> {
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 {
        return Err("the picture has no pixels".to_string());
    }
    if width > MAX_SIDE || height > MAX_SIDE {
        return Ok(Decoded::TooLarge(format!(
            "the picture is {width}×{height}: a side may be at most {MAX_SIDE} pixels, the most a JPEG can hold; send a smaller picture"
        )));
    }
    let count = u64::from(width) * u64::from(height);
    if count > max_pixels as u64 {
        return Ok(Decoded::TooLarge(format!(
            "the picture is {width}×{height}, {count} pixels, more than `maxPixels` ({max_pixels}): raise it to read pictures this large"
        )));
    }
    let needed = count as usize * CHANNELS;
    if needed > room {
        return Ok(Decoded::Room(needed));
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some((needed as u64).saturating_mul(2).saturating_add(1 << 20));
    decoder.set_limits(limits).map_err(|e| e.to_string())?;
    let orientation = decoder.orientation().map_err(|e| e.to_string())?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    image.apply_orientation(orientation);
    let rgba = image.into_rgba8();
    let (width, height) = rgba.dimensions();
    let rgba = rgba.into_raw();
    let has_alpha = rgba
        .as_chunks::<CHANNELS>()
        .0
        .iter()
        .any(|pixel| pixel[3] != u8::MAX);
    Ok(Decoded::Pixels(Pixels {
        width,
        height,
        has_alpha,
        rgba,
    }))
}

/// The bytes a decoder reads, which refuse to be read once `deadline`
/// has passed: a native isn't interrupted, so a decoder made to work
/// long on a small file is stopped here, as it asks for more of it.
pub(crate) struct Deadlined<'a> {
    inner: Cursor<&'a [u8]>,
    deadline: Option<Instant>,
}

impl Deadlined<'_> {
    fn check(&self) -> std::io::Result<()> {
        match self.deadline {
            Some(deadline) if Instant::now() >= deadline => Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "the request's time ran out while the picture was read",
            )),
            _ => Ok(()),
        }
    }
}

impl Read for Deadlined<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.check()?;
        self.inner.read(buf)
    }
}

impl BufRead for Deadlined<'_> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        self.check()?;
        self.inner.fill_buf()
    }

    fn consume(&mut self, amount: usize) {
        self.inner.consume(amount);
    }
}

impl Seek for Deadlined<'_> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.check()?;
        self.inner.seek(to)
    }
}

fn format_name(format: ImageFormat) -> String {
    format!("{format:?}").to_uppercase()
}

/// The box a picture is fitted to: the region of the source used, and
/// the size it's drawn at.
#[derive(Debug, PartialEq)]
struct Plan {
    /// Left, top, width, height of the source region, in source pixels.
    crop: (f64, f64, f64, f64),
    out: (u32, u32),
}

/// `fit` as `'cover'` or `'inside'`, without enlarging unless asked.
fn plan(source: (u32, u32), target: (u32, u32), cover: bool, enlarge: bool) -> Plan {
    let (sw, sh) = (f64::from(source.0), f64::from(source.1));
    let (tw, th) = (f64::from(target.0), f64::from(target.1));
    let whole = (0.0, 0.0, sw, sh);
    let size = |w: f64, h: f64| ((w.round() as u32).max(1), (h.round() as u32).max(1));
    if cover {
        // The largest region of the box's shape, from the centre.
        let scale = (tw / sw).max(th / sh);
        let (cw, ch) = (tw / scale, th / scale);
        let crop = ((sw - cw) / 2.0, (sh - ch) / 2.0, cw, ch);
        if scale > 1.0 && !enlarge {
            // Not enlarged: the same region, at its own size.
            return Plan {
                crop,
                out: size(cw, ch),
            };
        }
        return Plan {
            crop,
            out: (target.0, target.1),
        };
    }
    let mut scale = (tw / sw).min(th / sh);
    if !enlarge {
        scale = scale.min(1.0);
    }
    Plan {
        crop: whole,
        out: size(sw * scale, sh * scale),
    }
}

/// The box `resize` is asked for, as sides it can make: each from 1 to
/// [`MAX_SIDE`], or the reason it panics.
fn check_box(width: i64, height: i64) -> Result<(u32, u32), String> {
    if width < 1 || height < 1 {
        return Err(format!(
            "can't resize to {width}×{height}: both sides have to be at least 1"
        ));
    }
    let side = |n: i64| u32::try_from(n).ok().filter(|n| *n <= MAX_SIDE);
    match (side(width), side(height)) {
        (Some(width), Some(height)) => Ok((width, height)),
        _ => Err(format!(
            "can't resize to {width}×{height}: a side may be at most {MAX_SIDE} pixels, the most a JPEG can hold; pick a smaller box"
        )),
    }
}

/// `image.resize(width, height, fit, enlarge)`.
fn resize(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let source = read_pixels(vm, vm.arg(args, 0))?;
    let target_width = vm.arg(args, 1).as_int();
    let target_height = vm.arg(args, 2).as_int();
    let (target_width, target_height) = check_box(target_width, target_height).map_err(panic)?;
    let cover = vm.arg(args, 3).as_str() == "cover";
    let enlarge = matches!(vm.arg(args, 4), Value::Bool(true));
    let plan = plan(
        (source.width, source.height),
        (target_width, target_height),
        cover,
        enlarge,
    );
    vm.room_for(plan.out.0 as usize * plan.out.1 as usize * CHANNELS)?;
    vm.check_limits()?;
    let src = FirImage::from_vec_u8(source.width, source.height, source.rgba, PixelType::U8x4)
        .map_err(|e| wrong(&e.to_string()))?;
    let mut dst = FirImage::new(plan.out.0, plan.out.1, PixelType::U8x4);
    let (left, top, width, height) = plan.crop;
    let options = ResizeOptions::new()
        .resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3))
        .crop(left, top, width, height);
    Resizer::new()
        .resize(&src, &mut dst, &options)
        .map_err(|e| wrong(&e.to_string()))?;
    vm.check_limits()?;
    Ok(pixels_value(
        vm,
        Pixels {
            width: plan.out.0,
            height: plan.out.1,
            has_alpha: source.has_alpha,
            rgba: dst.into_vec(),
        },
    ))
}

/// `image.toJpeg(quality)`: see-through pixels shown over white.
fn to_jpeg(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let pixels = read_pixels(vm, vm.arg(args, 0))?;
    let quality = vm.arg(args, 1).as_int();
    let quality = u8::try_from(quality)
        .ok()
        .filter(|q| (1..=100).contains(q))
        .ok_or_else(|| {
            panic(format!(
                "a JPEG's quality is 1 to 100, and this is {quality}"
            ))
        })?;
    vm.check_limits()?;
    let rgb: Vec<u8> = pixels
        .rgba
        .as_chunks::<CHANNELS>()
        .0
        .iter()
        .flat_map(|p| {
            [
                over_white(p[0], p[3]),
                over_white(p[1], p[3]),
                over_white(p[2], p[3]),
            ]
        })
        .collect();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
        .write_image(&rgb, pixels.width, pixels.height, ExtendedColorType::Rgb8)
        .map_err(|e| wrong(&e.to_string()))?;
    Ok(Value::bytes(out))
}

/// One colour channel shown over white at this alpha, rounded: what a
/// see-through pixel becomes in a JPEG.
fn over_white(channel: u8, alpha: u8) -> u8 {
    let (channel, alpha) = (u32::from(channel), u32::from(alpha));
    ((channel * alpha + 255 * (255 - alpha) + 127) / 255) as u8
}

/// `image.toPng()`: exact, keeping transparency.
fn to_png(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let pixels = read_pixels(vm, vm.arg(args, 0))?;
    vm.check_limits()?;
    let mut out = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut out);
    if pixels.has_alpha {
        encoder
            .write_image(
                &pixels.rgba,
                pixels.width,
                pixels.height,
                ExtendedColorType::Rgba8,
            )
            .map_err(|e| wrong(&e.to_string()))?;
    } else {
        let rgb: Vec<u8> = pixels
            .rgba
            .as_chunks::<CHANNELS>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        encoder
            .write_image(&rgb, pixels.width, pixels.height, ExtendedColorType::Rgb8)
            .map_err(|e| wrong(&e.to_string()))?;
    }
    Ok(Value::bytes(out))
}

/// The `parse` native's work on arbitrary bytes, without a VM: what the
/// fuzz target calls. Returns the problem, or the decoded size.
pub fn parse_for_fuzzing(data: &[u8], max_pixels: i64) -> Result<(u32, u32), String> {
    let source = Deadlined {
        inner: Cursor::new(data),
        deadline: None,
    };
    let reader = ImageReader::new(source)
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    match catch_unwind(AssertUnwindSafe(|| decode(reader, max_pixels, usize::MAX))) {
        Ok(Ok(Decoded::Pixels(pixels))) => Ok((pixels.width, pixels.height)),
        Ok(Ok(Decoded::TooLarge(reason))) => Err(reason),
        Ok(Ok(Decoded::Room(bytes))) => Err(format!("no room for {bytes} bytes")),
        Ok(Err(reason)) => Err(reason),
        Err(_) => Err("a decoder panicked".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `'cover'` fills the box, cropping from the centre; `'inside'`
    /// keeps the whole picture. A 400×200 source into a 100×100 box: the
    /// two differ, and a swapped width and height would show.
    #[test]
    fn cover_and_inside_differ_on_a_wide_picture() {
        let cover = plan((400, 200), (100, 100), true, false);
        assert_eq!(cover.out, (100, 100));
        assert_eq!(cover.crop, (100.0, 0.0, 200.0, 200.0));
        let inside = plan((400, 200), (100, 100), false, false);
        assert_eq!(inside.out, (100, 50));
        assert_eq!(inside.crop, (0.0, 0.0, 400.0, 200.0));
    }

    /// A picture smaller than the box isn't enlarged unless asked: under
    /// `'cover'` it's cropped to the box's shape at its own size.
    #[test]
    fn a_small_picture_is_not_enlarged_unless_asked() {
        assert_eq!(plan((40, 20), (100, 100), false, false).out, (40, 20));
        assert_eq!(plan((40, 20), (100, 100), false, true).out, (100, 50));
        let cover = plan((40, 20), (100, 100), true, false);
        assert_eq!(cover.out, (20, 20));
        assert_eq!(cover.crop, (10.0, 0.0, 20.0, 20.0));
        assert_eq!(plan((40, 20), (100, 100), true, true).out, (100, 100));
    }

    /// A see-through pixel is shown over white, not black: the witness
    /// is a fully transparent black pixel, which a dropped alpha would
    /// leave black.
    #[test]
    fn transparency_is_flattened_onto_white() {
        assert_eq!(over_white(0, 0), 255);
        assert_eq!(over_white(200, 255), 200);
        assert_eq!(over_white(0, 128), 127);
    }

    /// A decoder reads the deadline as it reads the file: with the time
    /// up, a picture that reads in time is refused, saying so.
    #[test]
    fn a_decoder_stops_when_the_time_is_up() {
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(&[0u8; 4 * 3 * 3], 3, 3, ExtendedColorType::Rgba8)
            .unwrap();
        let read = |deadline: Option<Instant>| {
            let source = Deadlined {
                inner: Cursor::new(&png[..]),
                deadline,
            };
            let reader = ImageReader::with_format(source, ImageFormat::Png);
            match decode(reader, 9, usize::MAX) {
                Ok(Decoded::Pixels(pixels)) => Ok((pixels.width, pixels.height)),
                Ok(_) => Err(String::from("refused")),
                Err(reason) => Err(reason),
            }
        };
        let later = Instant::now() + std::time::Duration::from_secs(60);
        assert_eq!(read(Some(later)), Ok((3, 3)));
        let passed = Instant::now() - std::time::Duration::from_millis(1);
        assert!(
            read(Some(passed))
                .unwrap_err()
                .contains("the request's time ran out"),
            "{:?}",
            read(Some(passed))
        );
    }

    /// The header is checked before any pixels are made: a picture that
    /// claims more pixels than allowed is refused, whatever its data.
    #[test]
    fn a_picture_past_max_pixels_is_refused_from_its_header() {
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(&[0u8; 4 * 3 * 3], 3, 3, ExtendedColorType::Rgba8)
            .unwrap();
        assert_eq!(parse_for_fuzzing(&png, 9), Ok((3, 3)));
        assert!(
            parse_for_fuzzing(&png, 8)
                .unwrap_err()
                .contains("more than `maxPixels` (8)")
        );
    }

    /// A PNG `width` pixels wide and one tall, all black.
    fn png_row(width: u32) -> Vec<u8> {
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                &vec![0u8; width as usize * 3],
                width,
                1,
                ExtendedColorType::Rgb8,
            )
            .unwrap();
        png
    }

    /// A side may be as long as a JPEG's: 65,535 is read and 65,536 is
    /// refused from the header, whatever `maxPixels` allows. 32,768, one
    /// past the side once allowed, is read.
    #[test]
    fn a_side_may_be_as_long_as_a_jpegs() {
        assert_eq!(parse_for_fuzzing(&png_row(32_768), 32_768), Ok((32_768, 1)));
        assert_eq!(parse_for_fuzzing(&png_row(65_535), 65_535), Ok((65_535, 1)));
        assert_eq!(
            parse_for_fuzzing(&png_row(65_536), 25_000_000),
            Err(String::from(
                "the picture is 65536×1: a side may be at most 65535 pixels, the most a JPEG can hold; send a smaller picture"
            ))
        );
    }

    /// `resize` makes a side up to 65,535 long, and panics one past it,
    /// for either side.
    #[test]
    fn a_box_may_be_as_long_as_a_jpeg() {
        assert_eq!(check_box(65_535, 1), Ok((65_535, 1)));
        assert_eq!(check_box(1, 65_535), Ok((1, 65_535)));
        let refused = |width, height| {
            format!(
                "can't resize to {width}×{height}: a side may be at most 65535 pixels, the most a JPEG can hold; pick a smaller box"
            )
        };
        assert_eq!(check_box(65_536, 1), Err(refused(65_536, 1)));
        assert_eq!(check_box(1, 65_536), Err(refused(1, 65_536)));
        assert_eq!(
            check_box(0, 1),
            Err(String::from(
                "can't resize to 0×1: both sides have to be at least 1"
            ))
        );
    }
}
