# Check translations and work with translators

A translation is rarely finished when the code is. A language may be only partly translated, and a message can change after someone translates it. Skate's checks report both, so a visitor never sees a gap that nobody chose.

## A partial translation {#partial}

German isn't in the translator's `complete` list, so its message file is **partial**: it may lack messages. A page shows each message it lacks in English, the default. The message file can't add a message that the complete message files don't have (E0752) ([*Translated messages*](../std/i18n.md#translated-messages)).

`skate check` reports each missing message until someone chooses what a visitor sees instead. Without its `allow` line, the German message file below gets this warning:

```text
warning[L0016]: `i18n/pages.de.mf2` has no `cookie`
  ╭▸ i18n/pages.de.mf2:2:1
2 │ @locale de
  ╰ help: translate it into `i18n/pages.de.mf2`: `cookie = Your language is kept in a {#link}cookie{/link}.`; or name the language that should supply German's missing messages, `fallback = { de: '…' }`; or acknowledge it in the file: `# allow L0016 cookie: why`
```

You can deal with a missing message in three ways, and each is written where a reader can find it ([*Missing messages*](../std/i18n.md#missing-messages)):

- Add the translation.
- Give a `fallback` in the code, so that another language supplies the missing messages: Spanish for Italian, for example.
- Add an `allow` line to the message file, with the reason.

The example uses an `allow` line:

<!-- example: examples/translations/i18n/pages.de.mf2 -->
```text
# The site's text, in German: a partial message file, still being translated.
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

When `skate serve` starts, it also names each language whose missing messages come from the default, and says how much of the language is translated. Skate serves a message file as soon as it's in the folder that `addMessages` reads. If a language isn't ready to show, keep its message file outside that folder.

## What's missing, and from where {#report}

`skate check --translations` lists each language's missing messages. For each one, it gives the default's text, which a translator can start from, and says which language the message comes from instead:

```text
de (German): 1 of 5 messages missing
  i18n/pages
    cookie  ← en  Your language is kept in a {#link}cookie{/link}.
```

`--translations=all` shows every message. Use `--locale` to choose the languages to show side by side, and `--match` to show only some keys (`--match 'entries.*'`):

```text
i18n/pages     de                          fr
title          Notizen                     Notes
hello          Hallo, {$name}!             Bonjour, {$name} !
cookie         ← en                        Votre langue est gardée dans un {#link}cookie{/link}.
switch         Diese Seite lesen auf       Lire cette page en
entries.count  .input {$count :integer} …  .input {$count :integer} …
```

## Working with translators {#translators}

- **Write a note for the translator** as a `#` comment directly above a message. Say who sees the message, what the placeholder holds, and how long the text may be. An editor shows the note on hover over `t.hello`, with the default's text and the languages the message is in ([*Translated messages*](../std/i18n.md#translated-messages)).
- **A message file is plain text**: a W3C Message Resources file of MessageFormat 2 messages. A translator can work in it directly, or in a tool that reads the format ([*Message files*](../tools/message-files.md)). The format keeps every comment and blank line, so when a tool reads a message file and writes it back, nothing else changes.
- **When a message's meaning changes, change its key.** Skate then refuses a partial message file's entry for the old key, because there is no such message to translate, and reports the new key as missing. No language can keep a translation of the old sentence. When a change keeps the meaning (a typo, a comma), keep the key.

## Testing each language {#tests}

The tests send requests the way browsers do: with an `Accept-Language` header, a `language` cookie, or neither. They check these things:

- the choice of language;
- the message that the partial German file lacks, which English supplies;
- each language's plural rules (in French, 0 and 1 are both `one`, but the page's text for them differs);
- how each language writes a number;
- the escaping of a filled name.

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
