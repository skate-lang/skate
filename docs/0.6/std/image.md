# @skate.image

```sk8
import @skate.image [Image, InvalidImage, Fit];
```

Needs no [permissions](../tools/permissions.md).

Pictures: read one from bytes, resize it, and write it back out.
There's enough here for thumbnails, and room to add more.
`import @skate.image [Image];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Errors](#errors)

**All names:** [`Fit`](#Fit) · [`Image`](#Image) · [`Image.parse`](#Image.parse) · [`InvalidImage`](#InvalidImage) · [`hasAlpha`](#Image.hasAlpha) · [`height`](#Image.height) · [`resize`](#Image.resize) · [`toJpeg`](#Image.toJpeg) · [`toPng`](#Image.toPng) · [`width`](#Image.width)

A thumbnail is three steps:
`(try Image.parse(upload)).resize(320, 320, 'cover').toJpeg()`.

## Recipes {#recipes}

#### Images {#images}

```sk8
import @skate.http [Request, Response];

constant handleUpload = (request: Request, response: Response): Result<Response, Error> => {
    constant photo = try Image.parse(request.body); // a JPEG, PNG, WebP or GIF
    constant thumbnail = photo.resize(320, 320, 'cover').toJpeg();
    return ok(response.setBody(thumbnail, 'image/jpeg'));
};
```

- **[`Image.parse`](#Image.parse) does all its work at once**, so nothing after it
  can fail. **It always turns the picture upright**, from the
  camera's orientation tag, **and drops everything else in the
  file**, including the GPS position. So what's made from it can't
  reveal where a photo was taken.
- **An `Image` holds its pixels**, so it isn't plain data. Write it
  out with [`Image.toJpeg`](#Image.toJpeg) or [`Image.toPng`](#Image.toPng).
- **A thumbnail takes a worker's time** (tens of milliseconds for a
  phone photo). Make it once, when the picture arrives, and store it
  (`bytes` binds as a BLOB), rather than make it for each view.
  Reading a picture stops when the request's time is up
  (`limits.time`), as a loop would, even if the file was made to be
  slow to decode: the decoder reads the clock each time it reads
  more of the file.
- **(later):** WebP output, crop and rotate, `'contain'` with a
  background colour, blur and sharpen, overlays and text, AVIF and
  HEIC, animation, reading at a reduced size, and converting a file's
  own colour profile to sRGB.

## Types {#types}

### Image {#Image}

```sk8
type Image = opaque(ImagePixels)
```

A picture: a grid of pixels, as immutable as `bytes`. It's always
upright. It carries none of the file's metadata, so what's made from
it can't reveal where a photo was taken.

#### Image.parse {#Image.parse}

```sk8
constant Image.parse = (data: bytes, maxPixels: integer = 25_000_000): Result<Image, InvalidImage>
```

Reads the picture in `data`: a JPEG, PNG, WebP, or GIF (its first
frame). The bytes themselves say which format it is. The picture is
turned upright from the camera's orientation tag, and everything
else in the file is dropped. Colours are kept as the file has them;
converting a file's own colour profile to sRGB is **(later)**.

A picture with more than `maxPixels` pixels is refused as
`'tooLarge'`, from its header, before any memory is taken for it. To
read a larger one, such as a long panorama, raise `maxPixels`
(`maxPixels = 40_000_000` reads one of 20,000 by 2,000). A side
longer than 65,535 is refused the same way, whatever `maxPixels`
says. That's the most a JPEG can hold, so every `Image` can be
written as one. A picture that would go past the request's memory
limit stops the request, as any other value would.

#### width {#Image.width}

```sk8
property width = (self: Image): integer
```

The picture's width, in pixels.

#### height {#Image.height}

```sk8
property height = (self: Image): integer
```

The picture's height, in pixels.

#### hasAlpha {#Image.hasAlpha}

```sk8
property hasAlpha = (self: Image): boolean
```

Whether any pixel is see-through, even slightly. JPEG can't keep
transparency, so use this to choose between [`Image.toPng`](#Image.toPng) and
[`Image.toJpeg`](#Image.toJpeg).

#### resize {#Image.resize}

```sk8
constant resize = (self: Image, width: integer, height: integer, fit: Fit, enlarge: boolean = false): Image
```

The picture fitted to a box of `width` by `height`, resampled with
Lanczos3. Its shape is never distorted. A picture smaller than the
box isn't enlarged unless you set `enlarge`. Under `'cover'`, it's
cropped to the box's shape at its own size instead. A size below 1
panics, and so does a side above 65,535 (the longest an `Image`
has). To fix only the width, give the picture's own height with
`'inside'`: `resize(1600, photo.height, 'inside')`.

#### toJpeg {#Image.toJpeg}

```sk8
constant toJpeg = (self: Image, quality: integer = 80): bytes
```

The picture as a JPEG. `quality` is 1 to 100 (anything else panics).
JPEG has no transparency: see-through pixels are shown over white.

#### toPng {#Image.toPng}

```sk8
constant toPng = (self: Image): bytes
```

The picture as a PNG: exact, and keeps transparency.

### Fit {#Fit}

```sk8
type Fit = 'cover' | 'inside'
```

How a picture is fitted to a box. `'cover'` fills the box and crops
what overflows, from the centre. `'inside'` keeps the whole picture,
as large as fits. There's no default.

## Errors {#errors}

### InvalidImage {#InvalidImage}

```sk8
type InvalidImage extends Error = {
    problem: 'unsupported' | 'damaged' | 'tooLarge',
    reason: string,
    getter message: string,
}
```

Bytes that [`Image.parse`](#Image.parse) couldn't read as a picture. `problem` says
which kind of problem it is, for code that handles each one
differently. `reason` explains it to a person, and names the format
or the numbers. The error carries no HTTP status, because where the
bytes came from decides whose mistake it is. If a decoder fails on
broken data, that's `'damaged'`, never a crash.

Source: `packages/skate/image.sk8`
