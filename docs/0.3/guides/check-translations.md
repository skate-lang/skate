# Check translations and work with translators

A translation is rarely finished when the code is: a language may be partly translated, and a message changes after it's translated. Skate's checks keep both visible, so a visitor never meets a gap nobody chose.

## A partial translation {#partial}

German isn't in the translator's `complete` list, so its catalog is **partial**: it may lack messages, and each one it lacks is shown in English, the default. It can't add a message the complete catalogs don't have (E0752) ([*Translated messages*](../std/i18n.md#translated-messages)).

A gap is loud until someone chooses what fills it. Without its `allow` line, the German catalog below gets this from `skate check`:

```text
warning[L0016]: `i18n/pages.de.mf2` has no `cookie`
  ╭▸ i18n/pages.de.mf2:2:1
2 │ @locale de
  ╰ help: translate it into `i18n/pages.de.mf2`: `cookie = Your language is kept in a {#link}cookie{/link}.`; or name the language that should fill German's gaps, `fallback = { de: '…' }`; or acknowledge it in the file: `# allow L0016 cookie: why`
```

Each of the three choices is written down where a reader finds it: the translation, a `fallback` in the code (another language fills the gaps, Spanish for Italian, say), or an `allow` line in the catalog with the reason ([*Gaps in a translation*](../std/i18n.md#gaps)). The example acknowledges it:

<!-- example: examples/translations/i18n/pages.de.mf2 -->
```text
# The site's text, in German: a partial catalog, still being translated.
@locale de
---

# allow L0016 cookie: a visitor reads the cookie notice in English until it's translated

title = Notizen

hello = Hallo, {$name}!

switch = Diese Seite lesen auf

[entries]
count =
  .input {$count :integer}
  .match $count
  0   {{Noch keine Notizen.}}
  one {{{$count} Notiz.}}
  *   {{{$count} Notizen.}}
```

A language served with gaps that fall to the default is also announced when `skate serve` starts, with how much of it is translated. A catalog is served as soon as its file is in the folder `addMessages` reads, so a language that isn't ready to show stays outside it.

## What's missing, and from where {#report}

`skate check --translations` lists each language's missing messages, with the default's text for a translator to start from and where each one comes from instead:

```text
de (German): 1 of 5 messages missing
  i18n/pages
    cookie  ← en  Your language is kept in a {#link}cookie{/link}.
```

`--translations=all` shows every message, with `--locale` to pick the languages side by side; `--match` narrows the keys (`--match 'entries.*'`):

```text
i18n/pages     de                          fr
title          Notizen                     Notes
hello          Hallo, {$name}!             Bonjour, {$name} !
cookie         ← en                        Votre langue est gardée dans un {#link}cookie{/link}.
switch         Diese Seite lesen auf       Lire cette page en
entries.count  .input {$count :integer} …  .input {$count :integer} …
```

## Working with translators {#translators}

- **A note for the translator** is a `#` comment directly above a message: who sees it, what the placeholder holds, how long it may be. An editor shows it on hover over `t.hello`, with the default's text and the languages it's in ([*Translated messages*](../std/i18n.md#translated-messages)).
- **A catalog is plain text**, a W3C Message Resources file of MessageFormat 2 messages, so a translator can work in it directly, or in a tool that reads the format ([*Message files*](../tools/message-files.md)). The format keeps every comment and blank line, so a tool that reads a catalog and writes it back changes nothing else.
- **When a message's meaning changes, change its key.** A partial catalog's entry for the old key then has nothing to translate and is refused, and the new key shows as missing in it, so no language keeps a translation of a sentence that's gone. A change that keeps the meaning (a typo, a comma) keeps the key.

## Testing each language {#tests}

The tests send requests the way browsers do: with an `Accept-Language` header, a `language` cookie, or neither. They pin the choice of language, the partial German catalog's English gap, each language's plural rules (French's 0 and 1 are both `one`, but read differently), how each writes a number, and the escaping of a filled name.

<!-- example: examples/translations/src/index.test.sk8 -->
```sk8
// Tests call the app's `onRequest` with a request they build, so no
// server or network is involved. A filled text placeholder sits between
// U+2068 and U+2069, which keep a name in one script from reordering a
// sentence in another, so the expected text writes them as escapes, as
// it does French's narrow no-break space in a number, U+202F.

import @skate.http [Headers, Request, Response];
import @skate.test [assert, assertEqual, createResponse, describe, test];
import index [app, Context];

constant send = (request: Request): Response =>
    app.onRequest(request, createResponse(), Context({}));

// The page at `path`, for a browser asking for `languages` and holding
// `cookie`.
constant readPage = (path: string, languages: string = '', cookie: string = ''): string => {
    constant request = Request.create(
        'GET',
        path,
        headers = Headers({ 'accept-language': languages, cookie }),
    );
    return string(send(request).body) ?? panic('the page is text');
};

describe('the language', () => {
    test('is English when the browser asks for nothing served', () => {
        constant page = readPage('/', languages = 'ja');
        assert(page.contains('<html lang="en">'));
        assert(page.contains('<h1>Hello, \u{2068}world\u{2069}!</h1>'));
    });
    test('is the first served one the browser asks for', () => {
        constant page = readPage('/', languages = 'ja, fr-CA;q=0.9, de;q=0.8');
        assert(page.contains('<html lang="fr">'));
        assert(page.contains('<h1>Bonjour, \u{2068}world\u{2069} !</h1>'));
    });
    test('is the one the visitor chose, before the browser’s', () => {
        constant page = readPage('/', languages = 'fr', cookie = 'language=de');
        assert(page.contains('<html lang="de">'));
        assert(page.contains('<h1>Hallo, \u{2068}world\u{2069}!</h1>'));
    });
});

test('the page tells caches it depends on the language', () => {
    assertEqual(send(Request.create('GET', '/')).headers.get('vary'), 'Accept-Language, Cookie');
});

describe('a partial translation', () => {
    test('shows a message it lacks in English', () => {
        constant page = readPage('/', cookie = 'language=de');
        assert(
            page.contains('<p>Your language is kept in a <a href="/about-cookies">cookie</a>.</p>'),
        );
    });
});

describe('the count', () => {
    test('chooses by English plural rules', () => {
        assert(readPage('/?count=0').contains('<p>No notes yet.</p>'));
        assert(readPage('/?count=1').contains('<p>1 note.</p>'));
        assert(readPage('/?count=2').contains('<p>2 notes.</p>'));
    });
    test('chooses by French plural rules, where 0 and 1 are both one', () => {
        assert(
            readPage('/?count=0', languages = 'fr').contains('<p>Aucune note pour l’instant.</p>'),
        );
        assert(readPage('/?count=1', languages = 'fr').contains('<p>1 note.</p>'));
        assert(readPage('/?count=2', languages = 'fr').contains('<p>2 notes.</p>'));
    });
    test('is written as the language writes numbers', () => {
        assert(readPage('/?count=1234').contains('<p>1,234 notes.</p>'));
        assert(readPage('/?count=1234', languages = 'fr').contains('<p>1\u{202F}234 notes.</p>'));
    });
});

test('a name is escaped', () => {
    assert(readPage('/?name=<b>').contains('<h1>Hello, \u{2068}&lt;b&gt;\u{2069}!</h1>'));
});

type Choice = { language: string };

describe('choosing a language', () => {
    test('keeps it in a cookie for a year', () => {
        constant sent = send(
            Request.create('POST', '/language').setForm(Choice, Choice({ language: 'fr' })),
        );
        assertEqual(sent.status, 303);
        assertEqual(
            sent.headers.get('set-cookie'),
            'language=fr; Path=/; Max-Age=31536000; Secure; HttpOnly; SameSite=Lax',
        );
    });
    test('refuses a language there are no pages in', () => {
        constant sent = send(
            Request.create('POST', '/language').setForm(Choice, Choice({ language: 'ja' })),
        );
        assertEqual(sent.status, 400);
    });
});
```
