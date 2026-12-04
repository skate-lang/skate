# @skate.qr

```sk8
import @skate.qr [Correction, QrCode, QrTooLong];
```

Needs no [grants](../tools/grants.md).

QR codes (ISO/IEC 18004): text in, a square of dark and light
modules out, drawn as an SVG for a page. `import @skate.qr [QrCode];`

**On this page:** [Recipes](#recipes) · [Types](#types) · [Errors](#errors)

**All names:** [`Correction`](#Correction) · [`QrCode`](#QrCode) · [`QrCode.encode`](#QrCode.encode) · [`QrTooLong`](#QrTooLong) · [`modules`](#QrCode.modules) · [`toSvg`](#QrCode.toSvg)

The case it's for is the TOTP setup page, where an authenticator app
scans the `otpauth://` link `createSetupLink` gives; tickets, payment
links and "open this on your phone" are the same job. A TOTP setup
page is two steps:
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

- **UTF-8, with no ECI header.** The standard's default for byte mode
  is ISO 8859-1, but phone readers take UTF-8 and some refuse the
  header that would say so, so `é` and emoji are written as UTF-8
  bytes and read back as themselves.
- **It needs no capability**: making and drawing a code is
  arithmetic on the text.
- **(later):** PNG output (it needs an `Image` made from pixels),
  colours, a logo in the middle, Micro QR, kanji mode, structured
  append, `bytes` input, and reading a code.

## Types {#types}

### Correction {#Correction}

```sk8
type Correction = 'low' | 'medium' | 'quartile' | 'high'
```

How much damage a code survives: about 7%, 15%, 25% and 30% of its
modules (the standard's levels L, M, Q and H). Higher means a bigger
code for the same text.

### QrCode {#QrCode}

```sk8
type QrCode = opaque(QrModules)
```

A QR code (ISO/IEC 18004), made and finished: it can be drawn, and
its modules read, but not changed.

#### QrCode.encode {#QrCode.encode}

```sk8
constant QrCode.encode = (text: string, correction: Correction = 'medium'): Result<QrCode, QrTooLong>
```

The smallest code that holds `text`, as its UTF-8 in byte mode: one
of the standard's 40 versions, 21 to 177 modules a side, chosen by
length, with the mask the standard's penalty scoring prefers.
(Encoders read that scoring differently, so another may choose
another mask; every mask reads the same.) The code has exactly the
`correction` asked for, never more.

Text longer than the largest code holds is a [`QrTooLong`](#QrTooLong): 2,953
bytes at `'low'`, 2,331 at `'medium'`, 1,663 at `'quartile'` and
1,273 at `'high'`. Making a code can't fail otherwise.

#### modules {#QrCode.modules}

```sk8
property modules = (self: QrCode): boolean[][]
```

The modules, row by row from the top: `true` is a dark one. It's
square, 21 to 177 a side, without the light border around it: for
drawing the code some other way.

#### toSvg {#QrCode.toSvg}

```sk8
constant toSvg = (self: QrCode, border: integer = 4): Html
```

The code as an `<svg>` element: a white square with the dark modules
as one black path, and `border` light modules on every side (the
standard asks for 4; a negative one panics). It has a `viewBox` and
no size, so it fills the box it's put in, and the page's CSS decides
how large that is. It goes into an `html` template as an
interpolation, and a text template, `` `{code.toSvg()}` ``, gives
its markup for a file.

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

Text too long for any QR code at `correction`: it's `length` bytes as
UTF-8, and the largest code holds `maximum`. Its message says to
shorten the text or lower the correction, with both numbers.

Source: `packages/skate/qr.sk8`
