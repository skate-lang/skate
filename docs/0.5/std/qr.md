# @skate.qr

```sk8
import @skate.qr [Correction, QrCode, QrTooLong];
```

Needs no [permissions](../tools/permissions.md).

QR codes (ISO/IEC 18004): text becomes a square of dark and light
modules, drawn as an SVG for a page.
`import @skate.qr [QrCode];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Errors](#errors)

**All names:** [`Correction`](#Correction) · [`QrCode`](#QrCode) · [`QrCode.encode`](#QrCode.encode) · [`QrTooLong`](#QrTooLong) · [`modules`](#QrCode.modules) · [`toSvg`](#QrCode.toSvg)

The main use is the TOTP setup page, where an authenticator app
scans the `otpauth://` link that `createSetupLink` gives. Tickets,
payment links, and "open this on your phone" are the same job. A
TOTP setup page takes two steps:
`(try QrCode.encode(totp.createSetupLink('Shop', email))).toSvg()`.

## Recipes {#recipes}

#### QR codes {#qr-codes}

```sk8
import @skate.crypto [Totp];
import @skate.html [html];
import @skate.http [Response];

constant showSetup = (response: Response, totp: Totp, email: string): Result<Response, Error> => {
    constant code = try QrCode.encode(totp.createSetupLink('Skate Shop', email));
    return ok(response.setHtml(html`<div style="max-width: 16rem">{code.toSvg()}</div>`));
};
```

- **UTF-8, with no ECI header.** The standard's default for byte
  mode is ISO 8859-1, but phone readers take UTF-8, and some refuse
  the header that would announce it. So `é` and emoji are written as
  UTF-8 bytes, and they read back as themselves.
- **It needs no permission**: making and drawing a code is
  arithmetic on the text.
- **(later):** PNG output (it needs an `Image` made from pixels),
  colours, a logo in the middle, Micro QR, kanji mode, structured
  append, `bytes` input, and reading a code.

## Types {#types}

### Correction {#Correction}

```sk8
type Correction = 'low' | 'medium' | 'quartile' | 'high'
```

How much damage a code can have and still be read: about 7%, 15%,
25%, and 30% of its modules (the standard's levels L, M, Q, and H).
A higher level makes a bigger code for the same text.

### QrCode {#QrCode}

```sk8
type QrCode = opaque(QrModules)
```

A finished QR code (ISO/IEC 18004). You can draw it and read its
modules, but you can't change it.

#### QrCode.encode {#QrCode.encode}

```sk8
constant QrCode.encode = (text: string, correction: Correction = 'medium'): Result<QrCode, QrTooLong>
```

The smallest code that holds `text`, as its UTF-8 in byte mode. The
length of the text chooses one of the standard's 40 versions, 21 to
177 modules a side. The mask is the one that the standard's penalty
scoring prefers. (Encoders read that scoring differently, so another
may choose another mask. Every mask reads the same.) The code has
exactly the `correction` you ask for, never more.

Text that's longer than the largest code holds is a [`QrTooLong`](#QrTooLong). The
limit is 2,953 bytes at `'low'`, 2,331 at `'medium'`, 1,663 at
`'quartile'`, and 1,273 at `'high'`. Nothing else can make this
fail.

#### modules {#QrCode.modules}

```sk8
property modules = (self: QrCode): boolean[][]
```

The modules, row by row from the top, for drawing the code some
other way. `true` is a dark one. The grid is square, 21 to 177 a
side, without the light border around it.

#### toSvg {#QrCode.toSvg}

```sk8
constant toSvg = (self: QrCode, border: integer = 4): Html
```

The code as an `<svg>` element: a white square with the dark modules
as one black path, and `border` light modules on every side (the
standard asks for 4, and a negative number panics). The element has
a `viewBox` and no size, so it fills the box it's put in, and the
page's CSS decides how large that is. Put it into an `html` template
as an interpolation. For a file, a text template,
`` `{code.toSvg()}` ``, gives its markup.

## Errors {#errors}

### QrTooLong {#QrTooLong}

```sk8
type QrTooLong extends Error = {
    length: integer,
    maximum: integer,
    correction: Correction,
    getter message: string,
}
```

Text that's too long for any QR code at `correction`. The text is
`length` bytes as UTF-8, and the largest code holds `maximum`. The
message says to shorten the text or lower the correction, with both
numbers.

Source: `packages/skate/qr.sk8`
