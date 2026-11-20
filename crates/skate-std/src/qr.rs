//! `@skate.qr`: QR codes, made by `qrcodegen` and drawn as SVG here.
//!
//! A `QrCode` is `opaque(QrModules)`: its grid as `boolean[][]`, which
//! the `modules` property gives back as it is. `encode` always writes
//! one byte-mode segment of the text's UTF-8, with no ECI header, at
//! exactly the correction asked for: `qrcodegen`'s own `encode_text`
//! would pick numeric or alphanumeric mode for some texts and raise the
//! correction where the version has room, so the capacity in a
//! `QrTooLong` would depend on the text and the level on the version.

use qrcodegen::{QrCode, QrCodeEcc, QrSegment, Version};
use skate_vm::{Args, Trap, TrapKind, Value, Vm};

use crate::Natives;

pub(crate) const NATIVES: Natives = &[
    ("@skate.qr.QrCode.encode", encode),
    ("@skate.qr.QrCode.toSvg", to_svg),
];

fn wrong(what: &str) -> Trap {
    Trap::new(TrapKind::Internal, format!("`@skate.qr`: {what}"))
}

/// A `Correction` as `qrcodegen` names it.
fn correction(name: &str) -> Option<QrCodeEcc> {
    Some(match name {
        "low" => QrCodeEcc::Low,
        "medium" => QrCodeEcc::Medium,
        "quartile" => QrCodeEcc::Quartile,
        "high" => QrCodeEcc::High,
        _ => return None,
    })
}

/// The most bytes the largest code (version 40) holds in byte mode at
/// `level`: ISO/IEC 18004 table 7.
fn capacity(level: QrCodeEcc) -> usize {
    match level {
        QrCodeEcc::Low => 2953,
        QrCodeEcc::Medium => 2331,
        QrCodeEcc::Quartile => 1663,
        QrCodeEcc::High => 1273,
    }
}

/// The smallest code holding `text` in byte mode at exactly `level`,
/// with the mask the standard's penalty score prefers; `None` if no
/// version holds it.
fn make(text: &str, level: QrCodeEcc) -> Option<QrCode> {
    let segment = QrSegment::make_bytes(text.as_bytes());
    QrCode::encode_segments_advanced(&[segment], level, Version::MIN, Version::MAX, None, false)
        .ok()
}

/// The code's modules, row by row from the top: `true` is dark.
fn grid(code: &QrCode) -> Vec<Vec<bool>> {
    let size = code.size();
    (0..size)
        .map(|y| (0..size).map(|x| code.get_module(x, y)).collect())
        .collect()
}

/// `QrCode.encode(text, correction)`.
fn encode(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = vm.arg(args, 0).as_str().to_string();
    let name = vm.arg(args, 1).as_str().to_string();
    let level = correction(&name).ok_or_else(|| wrong("an unknown correction"))?;
    vm.check_limits()?;
    let Some(code) = make(&text, level) else {
        let error = vm.std_record(
            "QrTooLong",
            &[
                ("length", Value::Int(text.len() as i64)),
                ("maximum", Value::Int(capacity(level) as i64)),
                ("correction", Value::str(name)),
            ],
        );
        return Ok(Value::failure(error, Vec::new()));
    };
    let rows = grid(&code)
        .into_iter()
        .map(|row| Value::array(row.into_iter().map(Value::Bool).collect()))
        .collect();
    Ok(vm.std_record("QrModules", &[("grid", Value::array(rows))]))
}

/// `code.toSvg(border)`.
fn to_svg(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let border = vm.arg(args, 1).as_int();
    let Ok(border) = usize::try_from(border) else {
        return Err(Trap::new(
            TrapKind::Panic,
            format!("`border` is {border}: it can't be negative (the standard asks for 4)"),
        ));
    };
    let Value::Array(rows) = vm.field(vm.arg(args, 0), "grid") else {
        return Err(wrong("a code without its grid"));
    };
    let grid = rows
        .iter()
        .map(|row| match row {
            Value::Array(row) => Ok(row.iter().map(Value::as_bool).collect()),
            _ => Err(wrong("a grid row that isn't an array")),
        })
        .collect::<Result<Vec<Vec<bool>>, Trap>>()?;
    Ok(Value::str(svg(&grid, border)))
}

/// `grid` as an `<svg>` element with `border` light modules each side:
/// a white square, and one path drawing each row's runs of dark modules
/// as rectangles one module high. Coordinates are in modules, so the
/// `viewBox` is the code's size and the page's CSS scales it;
/// `crispEdges` keeps a scaled module from blurring into its neighbour.
fn svg(grid: &[Vec<bool>], border: usize) -> String {
    let side = grid.len() + 2 * border;
    let mut path = String::new();
    for (y, row) in grid.iter().enumerate() {
        let mut x = 0;
        while x < row.len() {
            if !row[x] {
                x += 1;
                continue;
            }
            let start = x;
            while x < row.len() && row[x] {
                x += 1;
            }
            let run = x - start;
            path.push_str(&format!(
                "M{} {}h{run}v1h-{run}z",
                start + border,
                y + border
            ));
        }
    }
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {side} {side}\" \
         shape-rendering=\"crispEdges\"><rect width=\"{side}\" height=\"{side}\" fill=\"#fff\"/>\
         <path d=\"{path}\" fill=\"#000\"/></svg>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text a reader finds in `code`, drawn with a 4-module border
    /// at 4 pixels a module: a second implementation, not ours.
    fn decode(code: &QrCode) -> String {
        let scale = 4;
        let border = 4;
        let side = ((code.size() + 2 * border) * scale) as usize;
        let mut image = rqrr::PreparedImage::prepare_from_greyscale(side, side, |x, y| {
            let module = |at: usize| (at as i32) / scale - border;
            if code.get_module(module(x), module(y)) {
                0
            } else {
                255
            }
        });
        let grids = image.detect_grids();
        assert_eq!(grids.len(), 1, "one code in the picture");
        let (_, text) = grids[0].decode().expect("the code reads");
        text
    }

    /// The UTF-8 choice, proven by a reader: a two-byte character and a
    /// four-byte one come back as themselves, not as their bytes read
    /// as Latin-1 (`Ã©`), which is what the standard's default for byte
    /// mode would give.
    #[test]
    fn accented_and_emoji_text_reads_back_as_itself() {
        for text in ["café crème", "two-factor 🔐 on"] {
            let code = make(text, QrCodeEcc::Medium).expect("fits");
            assert_eq!(decode(&code), text);
        }
    }

    /// A text that needs a large version reads back whole: 600 bytes at
    /// `'medium'` is past version 18's 560 and within version 19's 624
    /// (segno agrees). The version is pinned, so a reader that found only
    /// part of the text couldn't pass.
    #[test]
    fn a_long_text_needs_a_large_version_and_reads_back() {
        let text: String = (0..600)
            .map(|i| char::from(b'a' + (i % 26) as u8))
            .collect();
        let code = make(&text, QrCodeEcc::Medium).expect("fits");
        assert_eq!(code.version().value(), 19);
        assert_eq!(code.size(), 93);
        assert_eq!(decode(&code), text);
    }

    /// The mask is chosen by penalty score, not fixed. Encoders read the
    /// standard's four penalty rules differently, so these are texts
    /// where two other encoders, `qrcode` for Node (1.5) and Python's
    /// `qrcode` (8), choose the mask `qrcodegen` does (segno 1.6 chooses
    /// 7 and 3). Equal lengths, different masks: a fixed mask, or a
    /// score that ignored the data, fails one of them.
    #[test]
    fn the_mask_is_the_one_the_penalty_score_chooses() {
        for (text, mask) in [("abcdefgh", 2), ("12345678", 1)] {
            let code = make(text, QrCodeEcc::Medium).expect("fits");
            assert_eq!(code.version().value(), 1, "{text}");
            assert_eq!(code.mask().value(), mask, "{text}");
        }
    }

    /// The level asked for is the level made, even where the version
    /// has room for more: 3 bytes fit version 1 at `'high'`, and a
    /// raised level would draw different format bits.
    #[test]
    fn the_correction_is_never_raised() {
        for level in [
            QrCodeEcc::Low,
            QrCodeEcc::Medium,
            QrCodeEcc::Quartile,
            QrCodeEcc::High,
        ] {
            let code = make("abc", level).expect("fits");
            assert_eq!(code.error_correction_level(), level);
        }
    }

    /// The largest code's capacity at each level: the last byte that
    /// fits, and one more that doesn't.
    #[test]
    fn the_largest_code_holds_the_standards_capacity() {
        for level in [
            QrCodeEcc::Low,
            QrCodeEcc::Medium,
            QrCodeEcc::Quartile,
            QrCodeEcc::High,
        ] {
            let most = capacity(level);
            let code = make(&"x".repeat(most), level).expect("fits");
            assert_eq!(code.version().value(), 40);
            assert!(make(&"x".repeat(most + 1), level).is_none());
        }
    }

    /// Runs become one rectangle each, offset by the border; a light
    /// row draws nothing.
    #[test]
    fn the_svg_draws_each_run_once() {
        let grid = vec![
            vec![true, true, false],
            vec![false; 3],
            vec![false, true, true],
        ];
        assert_eq!(
            svg(&grid, 1),
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 5 5\" \
             shape-rendering=\"crispEdges\"><rect width=\"5\" height=\"5\" fill=\"#fff\"/>\
             <path d=\"M1 1h2v1h-2zM2 3h2v1h-2z\" fill=\"#000\"/></svg>"
        );
    }
}
