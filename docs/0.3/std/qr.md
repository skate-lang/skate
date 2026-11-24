# @skate.qr

## QR codes {#qr-codes}

<!-- fragment: lines from a handler that returns a `Result<Response, Error>` -->
```sk8
import @skate.qr [QrCode];

constant code = try QrCode.encode(totp.createSetupLink('Skate Shop', user.email));
return ok(response.setHtml(html`<div style="max-width: 16rem">{code.toSvg()}</div>`));
```

`@skate.qr` makes QR codes (ISO/IEC 18004) and draws them for a page: one type, a function to make one and one to draw it. The case it's for is the TOTP setup page, where an authenticator app scans the `otpauth://` link `createSetupLink` gives; tickets, payment links and "open this on your phone" are the same job.

- **`QrCode.encode(text, correction = 'medium')`** makes the smallest code that holds `text`, as its UTF-8 in byte mode: a version from 1 to 40, 21 to 177 modules a side, chosen by length. **`correction`** is how much damage the code survives: `'low'`, `'medium'`, `'quartile'` or `'high'` (the standard's L, M, Q and H, about 7%, 15%, 25% and 30%); higher means a bigger code for the same text, and the code has exactly the level asked for, never more. The mask is the one the standard's penalty scoring prefers; encoders read that scoring differently, so another encoder may draw the same text with another mask, and every mask reads the same.
- **UTF-8, with no ECI header.** The standard's default for byte mode is ISO 8859-1, but phone readers take UTF-8 and some refuse the header that would say so, so `é` and emoji are written as UTF-8 bytes and read back as themselves.
- **Text too long for the largest code is a `QrTooLong`**, with the text's `length` in bytes, the `maximum` the largest code holds and the `correction`; its message says to shorten the text or lower the correction, with both numbers. The largest code holds 2,953 bytes at `'low'`, 2,331 at `'medium'`, 1,663 at `'quartile'` and 1,273 at `'high'`. Making a code can't fail otherwise.
- **`toSvg(border = 4)`** draws the code as an `Html`: an `<svg>` element with a white square and the dark modules as one black path, and `border` light modules on every side (the standard asks for 4; a negative one panics). It has a `viewBox` and no size, so it fills the box it's put in and the page's CSS decides how large; it goes into an `html` template as a hole, and a text template, `` `{code.toSvg()}` ``, gives its markup for a file.
- **`modules`** is the grid, `boolean[][]`, row by row from the top, `true` for dark, without the border: for drawing it some other way.
- **It needs no capability**: making and drawing a code is arithmetic on the text.
- **(later):** PNG output (it needs an `Image` made from pixels), colours, a logo in the middle, Micro QR, kanji mode, structured append, `bytes` input, and reading a code.
