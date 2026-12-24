# Choose a visitor's language

[`matchLocale`](../std/i18n.md#Translator.matchLocale) chooses the language in this order:

1. a language the visitor chose (`preferred`);
2. each language their browser asks for, best first (`header`, the `Accept-Language` header);
3. the translator's default.

It never fails, so a page always has messages. The code in this guide comes from the app in [*Translate a page*](translate-a-page.md#translator).

## The browser's languages {#browser}

A browser sends the languages its user set, best first: `Accept-Language: ja, fr-CA;q=0.9, de;q=0.8`. If the app serves English, French, and German, that visitor gets French. Japanese isn't served, and `fr-CA` finds `fr`, because `matchLocale` drops the region from a tag to find a match.

To serve a regional catalog, add its file (`i18n/pages.fr-CA.mf2`). If it lacks a message, the page takes the message from `fr` ([*Translated messages*](../std/i18n.md#translated-messages)).

Some tags don't show which other language would suit the visitor. For example, a Swiss German speaker (`gsw`) reads German more easily than the default. For such a tag, name the language in the `fallback` of `Translator.create`: `{ gsw: 'de' }` ([`Translator.create`](../std/i18n.md#Translator.create)).

## A language the visitor chose {#choice}

A visitor may want to read in a language their browser doesn't ask for, because they use a shared computer or read a second language. They need a way to choose, and the app must remember the choice after the request.

The example keeps the choice in a cookie. Each page has a button for each other language, and the button posts to `/language`. There, `handleLanguage` checks that the app has pages in that language, sets the `language` cookie for a year, and redirects back ([`setCookie`](../std/http.md#cookies)). Every page then passes the cookie as `preferred`, which comes before the header:

- `preferred = request.cookies['language']` is `null` for a visitor who hasn't chosen, so the header decides.
- If a cookie names a language that is no longer served, `matchLocale` treats it as any other tag, then tries the header, then the default.

You can keep the choice in another place, and pass it as `preferred` in the same way:

- in a signed-in visitor's settings, read from the database;
- in the session ([*Cookies, locks and sessions*](../std/session.md));
- in the address, `/fr/notes`, with a route parameter. This gives each language its own URL, for search engines and for links to share.

## What the page says about its language {#page}

- **`<html lang="{t.locale}">`** tells the browser and a screen reader what language the page is in, so that they choose the right voice, fonts, and hyphenation. `Page.create(language = t.locale)` writes it.
- **`Vary: Accept-Language, Cookie`** tells a cache that the page at one address differs by those two headers. Without it, a cache in front of the server may give a French page to the next visitor.

The tests in [*Check translations*](check-translations.md#tests) send each kind of request: one that names no language the app serves, one with a browser's list, and one with a cookie that disagrees with the browser.
