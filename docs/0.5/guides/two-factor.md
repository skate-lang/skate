# Two-factor sign-in

The worked example, `examples/two-factor`, is a setup page with no JavaScript. It keeps a new secret in the session, and shows the secret as a QR code and as text. It turns two-factor on only when the visitor sends a code made from that secret. Its `index.test.sk8` reads the key from the page as a person would, and makes the code that their app would:

<!-- example: examples/two-factor/src/index.sk8 -->
```sk8
// Turning on two-factor sign-in, with no JavaScript: the worked example
// for `@skate.qr`, in `guides/two-factor`.
//
// - `GET /two-factor` makes a new TOTP secret, keeps it in the visitor's
//   session, and shows it as a QR code for an authenticator app to
//   scan, with the same secret as text for typing in by hand.
// - `POST /two-factor` takes the six digits the app then shows. Only a
//   code made from that secret turns two-factor on, so a user who
//   scanned nothing, or the wrong code, can't lock themselves out.
//
// A real app does this for a signed-in user, and keeps the secret with
// their row, encrypted (`EncryptionKey.encrypt`), once it's confirmed.
// Here the account is fixed, and the secret waits in the session.

import @skate.crypto [Totp];
import @skate.html [html, Html, Page];
import @skate.http [Application, Forbidden, Request, Response, Routes];
import @skate.qr [QrCode];
import @skate.secret [Secret];
import @skate.session [SessionStore];

// The account being set up, and the name the app shows beside its code.
constant account = 'ann@example.com';
constant issuer = 'Skate Shop';

// What the session holds between the two requests: the secret not yet
// confirmed, as `toBase32` writes it. Sessions are kept on the server,
// in `sessions.sqlite`; the browser holds only a random identifier.
export type Pending = { secret: string };

export type Context = { sessions: SessionStore<Pending> };

constant sessions = try SessionStore.create(Pending);

type Confirmation = { code: string };

constant pages = Routes.create(Context)
    .add('GET', '/two-factor', handleSetup)
    .add('POST', '/two-factor', handleConfirm)
    .finish();

constant respond = (request: Request, response: Response, context: Context): Response =>
    pages.dispatch(request, response, context).catch((error) => ok(response.answer(error)));

export constant app = Application.create(onRequest = respond, context = Context({ sessions }));

// `GET /two-factor`: a new secret each time the page is shown, so a
// reload starts again rather than showing an old one.
constant handleSetup = (
    request: Request,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    constant totp = Totp.generate();
    constant secret = totp.toBase32().reveal();
    constant saved = try context.sessions.update(
        request,
        response,
        (current) => Pending({ secret }),
    );
    // The `otpauth://` link is what the app reads from the picture. It
    // fits a small code at the default correction, `'medium'`.
    constant code = try QrCode.encode(totp.createSetupLink(issuer, account));
    return ok(saved.setHtml(renderSetup(code, secret)));
};

// `POST /two-factor`: the code from the app, checked against the
// secret the session holds.
constant handleConfirm = (
    request: Request,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    constant form = try request.decodeForm(Confirmation);
    constant pending = try context.sessions.read(request) ??
        fail Forbidden({ reason: 'open the setup page first' });
    constant totp = try Totp.parse(Secret.create(pending.secret));
    totp.verify(form.code.trim(), after = null) ??
        fail Forbidden({
            reason: 'that code doesn\'t match: scan the code again, or type the key in',
        });
    return ok(
        response.setHtml(
            renderPage(
                'Two-factor sign-in is on',
                html`<p>From now on, signing in as {account} asks for a code from your app.</p>`,
            ),
        ),
    );
};

// The code is drawn by `toSvg` as an `<svg>` element, which goes into
// the page as an interpolation like any other `Html`. It has no size of
// its own, so it fills the width of the box it's in.
constant renderSetup = (code: QrCode, secret: string): Html =>
    renderPage(
        'Turn on two-factor sign-in',
        html`<p>Scan this with your authenticator app:</p>
    <div style="max-width: 16rem">{code.toSvg()}</div>
    <p>Or type this key into it: <code>{secret}</code></p>
    <form method="post" action="/two-factor">
        <label>The six digits it shows <input name="code" inputmode="numeric" autocomplete="one-time-code" required /></label>
        <button type="submit">Turn on</button>
    </form>`,
    );

constant renderPage = (title: string, content: Html): Html => Page.create().finish({
    title,
    body: html`<main>
    <h1>{title}</h1>
    {content}
</main>`,
});
```
