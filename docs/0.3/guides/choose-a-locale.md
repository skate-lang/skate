# Choose a visitor's language

[`matchLocale`](../std/i18n.md#Translator.matchLocale) chooses the language, in this order: a language the visitor chose (`preferred`), then each language their browser asks for (`header`, the `Accept-Language` header, best first), then the translator's default. It never fails, so a page always has messages. [*Translate a page*](translate-a-page.md#translator) shows the app this guide's lines come from.

## The browser's languages {#browser}

A browser sends the languages its user set, best first: `Accept-Language: ja, fr-CA;q=0.9, de;q=0.8`. With English, French and German served, that visitor gets French: Japanese isn't served, and `fr-CA` finds `fr`, since a tag is matched by dropping its region. A regional catalog (`i18n/pages.fr-CA.mf2`) is served when its file is there, and one that lacks a message takes it from `fr` ([*Translated messages*](../std/i18n.md#translated-messages)).

A tag's shape can't lead everywhere: a Swiss German speaker (`gsw`) is better served German than the default. `Translator.create`'s `fallback` names the language for such a tag, `{ gsw: 'de' }` ([`Translator.create`](../std/i18n.md#Translator.create)).

## A language the visitor chose {#choice}

A visitor reading in a language their browser doesn't ask for (a shared computer, a second language) needs a way to choose, and the choice has to outlast the request. The example keeps it in a cookie: each page offers a button for each other language, which posts to `/language`, and `handleLanguage` checks it's a language there are pages in, sets the `language` cookie for a year and redirects back ([`setCookie`](../std/http.md#cookies)). Every page then passes the cookie as `preferred`, ahead of the header:

- `preferred = request.cookies['language']`, which is `null` for a visitor who hasn't chosen, so the header decides;
- a cookie that names a language no longer served is matched like any tag, and falls through to the header and the default.

The choice can live elsewhere: in a signed-in visitor's settings, read from the database, or in the session ([*Cookies, locks and sessions*](../std/session.md)). Or the address can carry it, `/fr/notes`, with a route parameter passed as `preferred`, which gives each language a URL of its own for search engines and links to share. Whichever it is, `preferred` is the one place it goes in.

## What the page says about its language {#page}

- **`<html lang="{t.locale}">`**, which `Page.create(language = t.locale)` writes, tells the browser and a screen reader what language the page is in, for its voice, its fonts and its hyphenation.
- **`Vary: Accept-Language, Cookie`** tells a cache that the page at one address differs by those two headers, so it doesn't hand a French page to the next visitor. Without it, a cache in front of the server may.

The tests in [*Check translations*](check-translations.md#tests) send each kind of request: no language served, a browser's list, and a cookie that disagrees with the browser. Next: [*Plurals and variants*](plurals-and-variants.md).
