# Templates and embedded languages

- **Backtick literals** are templates. A bare `` `…` `` is a text template. `` html`…` ``, `` xml`…` ``, `` sql`…` ``, `` regex`…` ``, and `` redis`…` `` are labelled with a language, which you import like any name (`import @skate.html [html];`). Libraries may add languages later. A space may separate a label from the backtick; the formatter removes it.
  - The only escapes are `` \` ``, `\{`, and `\\`. A `}` outside an interpolation is literal.
  - Every other backslash is kept, for the labelled language to read (`\d` in a pattern). So in a text template `\n` is a backslash and an `n`, and `\n`, `\t`, or `\r` there is a warning (L0024). For a line break, write a string in an interpolation, `` `{name}{'\n'}` ``. For a real backslash, double it, `\\n`.
- **Interpolations** `{expr}` put their values in immediately, as the template is built. **Placeholders** `{$name}` are filled later with `.fill({ … })`, which gives values to some or all of them. A query runs only once every placeholder is filled: `db.fetchAll(Row, query.fill({ since }))`.
  - A template's placeholders are part of its type: `Text<{ name: string }>`. **`string` is `Text<{}>`** (**provisional**).
  - A text template may use fewer placeholders than a type offers, never more: `` `{$day}/{$month}` `` and `'-'` both fit `Text<{ day: string, month: string, year: string }>`. `Html` and `Sql` need exactly the same placeholders.
- **A text template's interpolations show** each kind of value as follows:
  - text as itself, numbers exactly (`2.50`), `boolean`s, and `null` as nothing;
  - a query as the SQL it will run, with `?` for each bound value (never the values themselves; `db.preview(query)` writes those);
  - `Html` as its HTML;
  - record types through their `@toString`.

  Arrays, maps, and `Result`s are errors that say how to turn them into text (`{items.join(', ')}` for an array of text, `` {items.map((item) => `{item}`).join(', ')} `` for any other items).
- **An interpolation merges a template of its own language and shows every other.**
  - A text template in a text interpolation is still being built, so its placeholders become the enclosing template's.
  - A template of another language, such as a query or `Html`, is finished and only shown. So it must have no placeholders left, and it shows as its own text. One that still has them is refused, with the `fill` that finishes it. For a query, that `fill` goes on the query, because its placeholders are values it will bind, not text to insert.
- **`fill` gives values to placeholders by name** and returns the template with the rest unfilled. A placeholder accepts anything an interpolation can show (`{ @toString }`), unless an annotation says more (`Text<{ count: integer }>`).
  - When you fill every placeholder, you finish the template: it is a `string`, or a query or `Html` with nothing left to fill (`` email.fill({ name }).fill({ readyDate }) ``).
  - Where the template goes decides whether it had to be finished. If a finished template is needed, one with placeholders left is refused there, and the error names them (E0604).
  - A name the template has no placeholder for is refused at the `fill` (E0602).
- **When you give `fill` a template of the template's own language, it merges that template, as an interpolation does.** The new template's unfilled placeholders join the ones that are left. So `` `my name is {$firstName}, my full name is {$fullName}`.fill({ fullName: `{$firstName} {$lastName}` }) `` is a `Text<{ firstName, lastName }>` with one `firstName`, shown in both places once it's filled.
  - The value may even reuse the name it fills, which keeps that placeholder unfilled for the next `fill` (`` page.fill({ head: html`<link … />{$head}` }) ``).
  - A query given to a placeholder is merged in with its values, finished or not, because a query is never a value to bind.
  - A placeholder declared as a template type takes a template with placeholders of its own: `Html<{ head: Html }>` takes any HTML fragment, and the placeholders in that fragment stay unfilled.
- **Placeholders merge by name wherever templates are put together** (`fill`, `+`, an interpolation). One with no annotation takes the other's type. Two declared as different types are refused (E0601), even when one fits inside the other (`integer` and `integer | null`), because keeping either would quietly change what the other declared.
- **A template can choose between variants**, by the values of some of its placeholders: a translated message's `.match` ([*Translated messages*](../std/i18n.md#translated-messages)). `fill` fills the variants too. The template becomes its chosen variant once each placeholder it's chosen by has a value; until then it's open like any other. A template literal can't write one yet **(later)**.
- **What an interpolation does depends on the value's type.** A fragment of the same language is inserted as code or markup. Anything else is data, which is escaped or bound (**provisional**). To combine templates, use interpolations, `+`, and `join`.
- **SQL:** a value in an interpolation becomes a bound parameter (text, numbers, `decimal`, `boolean`, `null`), never part of the SQL text. A query (`Sql`) in an interpolation is inserted as SQL, with its own values.
  - `"{x}"` becomes a quoted identifier (with `"` doubled).
  - `'{x}'`, `${x}`, an interpolation in a comment, and a `?` are errors.
  - After an `ORDER BY` item, an interpolation is a sort direction. `'ASC' | 'DESC'` is checked when compiling, and a `string` when the query is built (anything else makes the query fail when it runs).
  - Join queries with a query between them, `conditions.join(sql` AND `)`, never with text.
  - A query's placeholders take any value SQL can bind. You give the values when the query runs, or earlier with `fill`.
- **HTML is parsed**, with errors for broken structure (closing tags are required).
  - **A void element closes itself:** `<br />`, `<input name="email" />`. A bare `<br>` is an error that `skate check --write` fixes. There is one spelling, so every tag visibly ends. The browser ignores the `/`, so the page means the same.
  - Loops and conditions are ordinary expressions (`{users.map((user) => html`<li>{user.name}</li>`)}`).
  - There are no components: reusable pieces are functions that return `Html`, called in an interpolation.
  - `Html` alone has no unfilled placeholders (`Html<{}>`), as `string` is `Text<{}>`.
  - A text template's interpolation shows an `Html` value's HTML as text, `` `{fragment}` ``. There is no way back, because a `string` is never `Html`.
  - **Join HTML fragments with a fragment between them**, `` items.join(html`<hr />`) ``, never with text, which would go in unescaped (E0670).
- **Where an HTML interpolation sits matters.** In element text and quoted attribute values, it is escaped (`& < > " '`). A URL attribute has more rules (next). Interpolations in these places are errors: unquoted attributes, tag or attribute names, comments, and (for now) `<script>` and `<style>` (inside SVG and MathML too), `on…`, `style=`, and a few attributes that change how content is interpreted. Pass data through `data-*` attributes instead, or as JSON (below).
- **The URL attributes** are, by the HTML standard's names, `href` and `src` on any element, `action` on `<form>`, `formaction` on `<button>` and `<input>`, `cite`, `poster` on `<video>`, `data` on `<object>`, and SVG's `xlink:href`. Every other attribute, `data-*` ones included, is text. In a URL attribute:
  - **An interpolation that is the whole value has its scheme checked.** Only `http`, `https`, `mailto`, `tel`, and relative URLs pass; anything else is replaced and logged.
  - **An interpolation that starts the URL of something the page loads as its own must be a `ResourceUrl`**, a path on this site or an `https` origin `skate.toml` lists. This applies to `<script src>`, `<link href>` (unless its `rel` only names an address, next), `<base href>`, `<iframe src>`, `<object data>`, and `<embed src>`. A `string` there could load a script from any site (E0659, [*What a page loads*](../std/html.md#resource-urls)).
  - **A `<link>` whose `rel` only names an address is a link**, checked as `<a href>` is. Every word of its `rel` must be `canonical`, `alternate`, `prev`, `next`, `author`, `license`, or `me`, written as fixed lowercase text before or after `href`. Its `href` then takes a `string`, so `<link rel="canonical" href="{address}" />` can give the page's absolute address, and a `javascript:` value is replaced and logged. Any other word, one that loads among them (`rel="alternate stylesheet"`), or no `rel`, keeps the `ResourceUrl` rule.
  - **An interpolation after a `?` or `#` is percent-encoded:** `href="/search?q={query}"`.
  - **An interpolation after a `/` or `:` holds one path segment**, percent-encoded with `/` too. So `href="/users/{name}"` with `a/b` is `/users/a%2Fb`, and a value can't add a segment or turn `/{p}` into another site's `//host`. Put a URL of several segments in an interpolation that is the whole value, `href="{path}"`, where its scheme is checked (a `ResourceUrl` in those six).
  - **A value of exactly `..` (or `.`) can't be encoded away**, because a browser reads `%2E%2E` as `..` too. So `/users/{name}` with `..` leads to `/`: at worst another page of the same site. If that matters, check such a value where it's made (a sign-up form).
  - **An interpolation after a fixed scheme is an error**, unless the scheme is one of those four (`src="data:text/html,{body}"`, E0649). So is one after an interpolation and a `:` that could make a scheme together (`href="{a}:{b}"`, E0643). An interpolation after a fixed `javascript:` is an error in any attribute, URL or not (`href="javascript:greet('{name}')"`), because a browser decodes a `javascript:` URL before running it.
- **A `boolean` or `null` interpolation as a whole attribute value includes or leaves out the attribute:** `disabled="{isDisabled}"`, and `title="{nickname}"` is left out when `nickname` is `null`.
- **A `<meta>` tag takes interpolations as any element does**, escaped as attribute values (`<meta property="og:title" content="{title}" />`, `<meta name="csrf-token" content="{token}" />`). The exception is `content` when the tag has `http-equiv`. That makes the `content` an instruction to the browser (`refresh` can send the visitor elsewhere), so it must be fixed text (E0642).
- **In SVG, what an animation sets and the values it sets it to are fixed text** (E0642). An interpolation in `attributeName`, `to`, `from`, `by`, or `values` on `<set>`, `<animate>`, `<animateMotion>`, or `<animateTransform>` is refused, whole or in part. Otherwise, `<set attributeName="href" to="{target}"/>` in an SVG `<a>` would set the link's `href` to a `javascript:` URL that escaping can't stop. Their timing (`dur`, `begin`, …) takes interpolations as any attribute does. So does a `<set>` outside SVG, which is an unknown HTML element there.
- **An interpolation that is the whole body of a JSON `<script>` writes its value as JSON.** This works under `type="application/json"` or `type="application/ld+json"` (in any case, with nothing else in the `type`).
  - The interpolation takes plain data, checked as `Json.encode` checks it (E0416). It is written as `Json.encode` writes it, with `<`, `>`, `&`, U+2028, and U+2029 as `\u003c`, `\u003e`, `\u0026`, `\u2028`, and `\u2029`. So no value can end the script, and the JSON still reads back as the value.
  - JSON's whitespace may stand around the interpolation, so you write JSON-LD as usual, `` html`<script type="application/ld+json">{recipe}</script>` `` or with the interpolation on a line of its own between the tags.
  - An interpolation in part of the body (`[{first}, 2]`), a placeholder there, and an interpolation in any other script type are errors (E0635). Build the whole value in Skate and make it the body.
- **An interpolation in an attribute a client library runs as code is an error** (E0656), as in `on…`. The browser decodes the attribute before the library reads it, so escaping can't stop a value from running.
  - The attributes are Alpine's `x-*`, `@*`, and `:*`, and htmx's `hx-on*`, `hx-vars`, `hx-vals`, `hx-headers`, and `hx-trigger`. Each htmx one is refused under the `data-hx-` prefix too (`data-hx-on:click`), which htmx reads as the same attribute.
  - Put the value in a `data-*` attribute and read it there, as `$el.dataset` in Alpine and `this.dataset` in htmx: `` html`<button data-name="{name}" x-on:click="greet($el.dataset.name)">Greet</button>` ``.
  - `hx-vals` and `hx-headers` are JSON, where a value could add a key of its own. Start them with `js:` to read the element (htmx 2.0.5 or later), as in htmx's CSRF pattern: `data-token="{token}" hx-headers='js:\{"X-CSRF-Token": this.dataset.token}'`. An interpolation in a JSON string there, escaped for JSON, is **(later)**.
  - Every interpolation in `hx-trigger` is refused, a poll's timing (`every {seconds}s`) included. Escaping leaves `[` alone, and a value with one starts a filter that htmx runs as JavaScript. Write the trigger as fixed text. If it varies, choose between whole templates: `` (fast) ? html`<div hx-get="/clock" hx-trigger="every 1s"></div>` : html`<div hx-get="/clock" hx-trigger="every 10s"></div>` ``.
- **There is no raw-HTML escape:** no interpolation inserts a `string` as HTML. HTML is an `Html` value, built by `html` templates. So a renderer builds its output with templates too, choosing each element in code, and is safe by construction. The one exception is the standard library's own: Markdown has a renderer, `renderMarkdown` ([*Markdown*](../std/markdown.md)), which can't write raw HTML either.
- **Placeholders are escaped like interpolations** in the same place. One in element text also takes `Html` (its type is `Html | { @toString }`). Anywhere else, it takes text only: `layout.fill({ title: 'Home', body: html`<p>Welcome</p>` })`.
- **The HTML parse is strict:** it never repairs markup the way browsers do, and each thing has one spelling, as XML would have it.
  - Every element is closed. A bare `<` in text is written `&lt;`. Comments are kept as written. `<div />` stays an error, because a browser never closes it.
  - **Every attribute value is quoted** (`class="card"`, not `class=card`, E0632). Only an attribute with no value, `<input disabled />`, is written bare.
  - **Names are lowercase and match exactly**, `<div>` … `</div>` and `onclick` (E0626). The exception is SVG's and MathML's mixed-case names, written as those specs spell them on their own elements: `viewBox`, `clipPath`, `foreignObject`, `definitionURL`.
  - **The only named character references are XML's five**, `&amp;`, `&lt;`, `&gt;`, `&quot;`, and `&apos;` (E0619). A template is UTF-8, so write `—` as itself. Write a character that's invisible or hard to type as a numeric reference, `&#160;`.
  - A browser drops a newline straight after `<pre>`, `<listing>`, and `<textarea>`. So before an interpolation there, the template writes a newline of its own for the browser to drop, and a value that starts with a newline keeps it.
- **Regular expressions** (`import @skate.regex [regex, Regex];`) are checked when the program is checked: `` constant isoDate = regex`(?<year>\d\{4})-(?<month>\d\{2})-(?<day>\d\{2})`; ``.
  - A pattern runs in time proportional to the text whatever it holds, so no input can make it hang. That rules out lookaround and backreferences, which are errors that say what to write instead (E0681, E0682).
  - Skate's three template escapes apply first, so you write every other backslash as usual (`\d`, `\.`, `\b`), and **a quantifier escapes its `{`**: `\d\{4}`, `\p\{L}` (E0169 fixes `\d{4}`).
  - **`\d` is `[0-9]`** and `\D` its complement, so a pattern can't accept digits `integer.parse` refuses. For a digit in any script, write `\p\{Nd}`. `\w`, `\s`, `\b`, `.`, and `(?i)` are Unicode.
  - Write flags in the pattern: `(?i)`, `(?m)`, `(?s)`, `(?x)`.
- **Named groups are typed:** `(?<year>…)` makes `isoDate` a `Regex<{ day: string, month: string, year: string }>`. A group that may not take part (under `?` or `*`, or in one branch of `|`) is `string | null`. `(…)` only groups; there are no numbered groups. A group's name is a field name, and each names one group (E0684).
- **An interpolation in a pattern** that holds a `string` matches that text exactly, as one unit, never as pattern syntax. So text that a user typed can't change what a pattern does. One that holds a `Regex` inserts it as code, with its groups and its own flags.
  - Anything else is an error (E0685), as are an interpolation inside `[…]` (E0686, for now) and a placeholder (E0687).
  - `Regex.compile(text)`, for a pattern whose syntax arrives at run time, is **(later)**.
  - A pattern that can match empty text gets a warning (L0010).

## XML {#xml}

`` xml`…` `` (`import @skate.xml [Xml, xml];`) writes XML as `html` writes HTML. One parser reads both, and XML's grammar is the core they share. **Everything above about HTML's structure, quoting, references, interpolations, placeholders, `+`, and `join` holds for XML, with `Xml` for `Html`**, and so does the escaping of `& < > " '`.

A literal may hold several elements, and fragments combine as in `html`: `{entries}` with `entries` an `Xml[]`, `header + body`, `` entries.join(xml` `) ``. An `Html` in an `xml` template is finished HTML, which is another language, so it's shown and escaped, as `<content type="html">` in an Atom feed wants.

XML leaves out what is HTML's own: void elements, attributes without a value (E0612), raw-text elements, and the URL, script, and client-library places. So `href="{url}"` is escaped text, and its scheme isn't checked. XML adds these rules, or does these things differently:

- **Any element may close itself**, `<link href="/" />`, and **names keep their case**, matched exactly (`<Entry>` … `</Entry>`, E0622).
- **A `boolean` shows as `true` or `false`**, because XML has no attribute without a value. `null` still leaves out an attribute that is its whole value.
- **A value's carriage return is written `&#13;`, and in an attribute its tab and line feed `&#9;` and `&#10;`**, so each reads back as itself rather than as a line feed or a space. A character XML 1.0 can't hold (a control character other than tab, line feed, and carriage return; U+FFFE; U+FFFF) becomes U+FFFD.
- **In fixed text, a bare `&` (E0607), `]]>` in content (E0608), `<` in an attribute value (E0627), and a character XML can't hold (E0613) are refused.**
- **Comments, processing instructions (`<?xml-stylesheet …?>`), and CDATA sections are written as they are**, with no interpolation inside (E0639). A comment can't contain `--` (E0629).
- **There is no `<!DOCTYPE>` (E0609), so no entity is ever declared, and no XML declaration (E0610)**, which `toBytes` writes. An interpolation can't be in an `xmlns` declaration (E0611), which says what every name under it means.

`toBytes` checks a document's own rules: it has one root element, and every namespace prefix is declared around its use. A template can't check them, because a fragment may use a prefix that the element it's put in declares: [`@skate.xml`](../std/xml.md).
