# @skate.image

## Images {#images}

<!-- fragment: lines from a handler that returns a `Result<Response, Error>` -->
```sk8
import @skate.image [Image];

constant photo = try Image.parse(request.body);                       // a JPEG, PNG, WebP or GIF
constant thumbnail = photo.resize(320, 320, 'cover').toJpeg();
return ok(response.setBody(thumbnail, 'image/jpeg'));
```

`@skate.image` reads a picture, resizes it and writes it back out: enough for thumbnails, with room for more.

- **`Image.parse(data, maxPixels = 25_000_000)`** reads a JPEG, PNG, WebP or GIF (its first frame), told apart by the bytes themselves, and does all its work at once, so nothing after it can fail. **It always turns the picture upright** from the camera's orientation tag **and drops everything else in the file**, GPS position included, so what's made from it can't leak where a photo was taken. Colours are kept as the file has them; converting a file's own colour profile to sRGB is **(later)**. A picture with more than `maxPixels` pixels, or a side over 32,767, is refused from its header before any memory is taken for it, and one that would pass the request's memory limit stops the request as any other value would.
- **A failure is an `InvalidImage`** with `problem: 'unsupported' | 'damaged' | 'tooLarge'` and a `reason` naming the format or the numbers; it carries no HTTP status, since where the bytes came from decides whose mistake it is. A decoder that fails on broken data is `'damaged'`, never a crash.
- **`width`, `height` and `hasAlpha`** are properties. **An `Image` holds its pixels**, so it isn't plain data; it's written out with **`toJpeg(quality = 80)`** (1 to 100; JPEG has no transparency, so see-through pixels are shown over white) or **`toPng()`** (exact, transparency kept).
- **`resize(width, height, fit, enlarge = false)`** fits the picture to a box without distorting it: `'cover'` fills the box and crops what overflows from the centre, `'inside'` keeps the whole picture as large as fits. There's no default fit. A picture smaller than the box isn't enlarged unless `enlarge` says so (under `'cover'` it's cropped to the box's shape at its own size). Resampling is Lanczos3. To fix only the width, give the picture's own height with `'inside'`: `resize(1600, photo.height, 'inside')`.
- **A thumbnail takes a worker's time** (tens of milliseconds for a phone photo), so make it once, when the picture arrives, and store it (`bytes` binds as a BLOB), rather than for each view.
- **(later):** WebP output, crop and rotate, `'contain'` with a background colour, blur and sharpen, overlays and text, AVIF and HEIC, animation, reading at a reduced size.
