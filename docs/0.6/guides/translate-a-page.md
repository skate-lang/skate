# Translate a page

This guide builds a page in English and French that uses the visitor's language. The text goes in message files: each one holds the site's text in one language. Skate reads the message files when it compiles the program, and the page reads each message as a typed field.

This is the first of four guides that build [`examples/translations`](#run-it). The next ones [choose the visitor's language](choose-a-locale.md), [count and choose between variants](plurals-and-variants.md), and [check a translation and work with translators](check-translations.md).

## Write the English message file {#english}

A message file holds one language's messages for one group of pages. It's a `.mf2` file beside the code: `i18n/pages.en.mf2`. Each line below its head is a message, `key = text`. A `#` comment above a message is a note for the translator, and `{$name}` is a placeholder that the code fills. [*Message files*](../tools/message-files.md) describes the format.

<!-- example: examples/translations/i18n/pages.en.mf2 -->
```text
# The site's text, in English. Each message is read in code by its key:
# `title` is `t.title`, and `count` under `[entries]` is `t.entries.count`.
@locale en
---

title = Notes

# Greets the visitor by the name in the address, `/?name=Ada`.
hello = Hello, {$name}!

# Under the greeting. The link goes to the page that explains cookies.
cookie = Your language is kept in a {#link}cookie{/link}.

# The button that changes the page's language to the one it names.
switch = Read this page in

[entries]
# How many notes there are.
count =
  .input {$count :integer}
  .match $count
  0   {{No notes yet.}}
  one {{{$count} note.}}
  *   {{{$count} notes.}}
```

## Read the message files into the program {#translator}

Build a [`Translator`](../std/i18n.md#Translator) once, as a top-level constant:

- `Translator.create('en', ['en', 'fr'])` says that English is the default, and that English and French are **complete**, so each must hold every message ([`Translator.create`](../std/i18n.md#Translator.create)).
- `.addMessages('i18n/pages')` reads every `i18n/pages.<locale>.mf2` file ([`addMessages`](../std/i18n.md#Translator.addMessages)).

Skate reads the message files when it compiles the program. If a message is missing, or the code fills a placeholder with the wrong type, `skate check` reports an error, so a visitor doesn't find the mistake.

In a handler, [`matchLocale`](../std/i18n.md#Translator.matchLocale) gives the messages in the visitor's language as `t`. **Each message is a field**, named by its key: `t.title`, or `t.entries.count` for `count` under `[entries]` ([*Messages as fields*](../std/i18n.md#messages)). `t.locale` is the language of the messages, for `Page.create(language = t.locale)`.

A message with placeholders is a template. Fill it with `fill`: `t.hello.fill({ name: query.name })` ([*Placeholders and numbers*](../std/i18n.md#placeholders)).

<!-- example: examples/translations/src/index.sk8 -->
```sk8
// A page in the visitor's language: English, French, or German where
// it's translated. The text is in `i18n/pages.<locale>.mf2`, read when
// the program is compiled; a visitor's choice of language is kept in a
// cookie, and otherwise their browser's `Accept-Language` decides.

import @skate.html [html, Page];
import @skate.http [Application, BadRequest, Request, Response, Routes];
import @skate.i18n [Translator];
import @skate.timestamp [Duration];

export type Context = {};

// English is the default, and English and French are complete: each
// holds every message. German is partial: a message it lacks is shown
// in English.
constant translator = Translator.create('en', ['en', 'fr']).addMessages('i18n/pages');

// The languages a visitor may choose, by the tag `matchLocale` takes,
// each named in its own language.
constant languages = [
    { tag: 'en', name: 'English' },
    { tag: 'fr', name: 'français' },
    { tag: 'de', name: 'Deutsch' },
];

// What the home page's address may say: `/?name=Ada&count=3`.
type HomeQuery = { name: string = 'world', count: integer = 0 };

// `GET /`.
constant handleHome = (
    request: Request,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    // The messages in the visitor's language: the one they chose, kept
    // in the `language` cookie, before the ones their browser asks for.
    constant t = translator.matchLocale(
        preferred = request.cookies['language'],
        header = request.headers.get('accept-language'),
    );
    constant query = try request.url.query.decode(HomeQuery);
    // Markup in a message marks words for the code to wrap: the message file
    // says where the link is, and the code what it is.
    constant cookie = t.cookie.fill({ link: html`<a href="/about-cookies">{$content}</a>` });
    constant buttons = languages.filter((language) => language.tag != t.locale).map((language) =>
        html`<button name="language" value="{language.tag}">{t.switch} {language.name}</button>`);
    constant body = html`<main>
    <h1>{t.hello.fill({ name: query.name })}</h1>
    <p>{t.entries.count.fill({ count: query.count })}</p>
    <p>{cookie}</p>
    <form method="post" action="/language">{buttons}</form>
</main>`;
    // The page depends on the header and the cookie, so a cache must
    // keep one copy for each.
    return ok(
        response.setHtml(
            Page.create(language = t.locale).finish({ title: t.title, body }),
        ).setHeader('vary', 'Accept-Language, Cookie'),
    );
};

type LanguageChoice = { language: string };

// `POST /language`: keeps the visitor's choice for a year, then shows
// the page again in it.
constant handleLanguage = (
    request: Request,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    constant choice = try request.decodeForm(LanguageChoice);
    if (languages.some((language) => language.tag == choice.language) == false) {
        fail BadRequest({ reason: `there's no page in {choice.language}` });
    }
    return ok(
        response.setCookie(
            'language',
            choice.language,
            maxAge = Duration.fromDays(365),
        ).redirect('/'),
    );
};

constant routes = Routes.create(Context)
    .add('GET', '/', handleHome)
    .add('POST', '/language', handleLanguage)
    .finish();

export constant app = Application.create(onRequest = respond, context = Context({}));

constant respond = (request: Request, response: Response, context: Context): Response =>
    routes.dispatch(request, response, context).catch((error) => ok(response.answer(error)));
```

Skate escapes the filled name like any interpolation in an `html` template, so `/?name=<b>` shows `<b>` as text. **Markup** in a message (`{#link}cookie{/link}`) marks words for the code to wrap. The message file says where the link goes in the sentence, and the code says what the link is, so a translation can't write HTML ([*Markup*](../std/i18n.md#markup)).

## Translate it into French {#french}

The French message file holds the same keys, with its own `@locale`. Because French is complete, Skate reports an error if the message file leaves a message out (E0753), or if it adds one that English doesn't have.

<!-- example: examples/translations/i18n/pages.fr.mf2 -->
```text
# The site's text, in French.
@locale fr
---

title = Notes

hello = Bonjour, {$name} !

cookie = Votre langue est gardée dans un {#link}cookie{/link}.

switch = Lire cette page en

[entries]
# French counts 0 and 1 as `one`; 0 has its own words here.
count =
  .input {$count :integer}
  .match $count
  0   {{Aucune note pour l’instant.}}
  one {{{$count} note.}}
  *   {{{$count} notes.}}
```

## Run it {#run-it}

The whole project is `examples/translations` in Skate's repository: the message files, the app above, a partial German message file, and the tests.

```sh
skate serve --profile development examples/translations/skate.toml
curl -H 'Accept-Language: fr' 'http://127.0.0.1:8080/?name=Ada&count=2'
```

Under the development profile, `skate serve` reads a message file again when it changes, as it does with code.
