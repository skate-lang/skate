use super::*;

fn fmt(text: &str) -> String {
    format(text).unwrap_or_else(|errors| panic!("syntax errors: {errors:#?}"))
}

#[test]
fn strings_use_single_quotes() {
    assert_eq!(
        fmt(r#"constant a = "it's"; constant b = "say \"hi\"";"#),
        "constant a = 'it\\'s';\nconstant b = 'say \"hi\"';\n"
    );
}

#[test]
fn a_blank_line_after_comments_is_kept() {
    let text = "// About this file.\n\nimport @skate.html [Html];\n";
    assert_eq!(fmt(text), text);
}

/// Doc comments stay directly above what they document, so formatting
/// never moves one onto something else (or onto nothing, an error). A
/// union with any documented alternative puts every alternative on its
/// own line, the first one too.
#[test]
fn doc_comments_stay_above_what_they_document() {
    let text = "//! The file.\n\
                /// A shape.\n\
                export type Shape =\n/// round\n'circle'\n  /// square\n        | 'square';\n\
                type User = {\n/// the id\nid: integer,\n  /// shown\n getter label: string = (self) => 'x',\n};\n";
    let expected = "//! The file.\n\
                    /// A shape.\n\
                    export type Shape =\n    /// round\n    'circle'\n    /// square\n    | 'square';\n\
                    type User = {\n    /// the id\n    id: integer,\n    /// shown\n    getter label: string = (self) => 'x',\n};\n";
    assert_eq!(fmt(text), expected);
    assert_eq!(fmt(expected), expected);
}

/// The lexer skips a byte order mark that starts a file, and the
/// formatter removes it. The rest of the file's hidden-character cases
/// are in the lexer's tests and `corpus/features/hidden_characters`.
#[test]
fn a_leading_byte_order_mark_is_removed() {
    let text = "\u{FEFF}// About this file.\nconstant a = 1;\n";
    assert_eq!(fmt(text), "// About this file.\nconstant a = 1;\n");
    assert_eq!(fmt("\u{FEFF}constant a = 1;\n"), "constant a = 1;\n");
    assert_eq!(meaning(text), meaning("constant a = 1;\n"));
}

/// A name is written composed (NFC): `é` as one character, not `e` and
/// U+0301. A string keeps its text, and so does a quoted key that isn't
/// composed, which can't lose its quotes without changing the key.
/// The feature case is `corpus/features/unicode_names`.
#[test]
fn names_are_written_composed_and_strings_as_they_are() {
    let decomposed = "constant cafe\u{301} = 'cafe\u{301}';\n\
                      constant t: Text<{ pre\u{301}nom: string }> = `{$pre\u{301}nom}`;\n\
                      constant f = (x: $E\u{301}le\u{300}ve): $E\u{301}le\u{300}ve => x;\n";
    let composed = "constant café = 'cafe\u{301}';\n\
                    constant t: Text<{ prénom: string }> = `{$prénom}`;\n\
                    constant f = (x: $Élève): $Élève => x;\n";
    assert_eq!(fmt(decomposed), composed);
    // The formatter's own check: the rewrite doesn't change the meaning.
    assert_eq!(meaning(decomposed), meaning(composed));
    // A string's spelling is its meaning, so `'é'` and `'e\u{301}'` differ.
    assert_ne!(
        meaning("constant a = 'é';\n"),
        meaning("constant a = 'e\u{301}';\n")
    );
    assert_eq!(
        fmt("constant a = { 'clé': 1 };\n"),
        "constant a = { clé: 1 };\n"
    );
    assert_eq!(
        fmt("constant a = { 'cle\u{301}': 1 };\n"),
        "constant a = { 'cle\u{301}': 1 };\n"
    );
}

/// An emoji in a name is written in its full form: `❤` gains the U+FE0F
/// that makes it the emoji, in a name, a placeholder and a type
/// variable. A string keeps its text, and so does a quoted key that
/// isn't in the full form. The feature case is
/// `corpus/features/emoji_names`.
#[test]
fn emoji_names_are_written_in_full_and_strings_as_they_are() {
    let short = "constant \u{2764} = '\u{2764}';\n\
                 constant t: Text<{ \u{263A}: string }> = `{$\u{263A}}`;\n\
                 constant f = (x: $\u{2764}): $\u{2764} => x;\n";
    let full = "constant \u{2764}\u{FE0F} = '\u{2764}';\n\
                constant t: Text<{ \u{263A}\u{FE0F}: string }> = `{$\u{263A}\u{FE0F}}`;\n\
                constant f = (x: $\u{2764}\u{FE0F}): $\u{2764}\u{FE0F} => x;\n";
    assert_eq!(fmt(short), full);
    assert_eq!(meaning(short), meaning(full));
    // An emoji that needs no U+FE0F, and one with a skin tone, are kept.
    assert_eq!(fmt("constant 👍🏽 = 1;\n"), "constant 👍🏽 = 1;\n");
    assert_eq!(
        fmt("constant a = { '\u{2764}': 1 };\n"),
        "constant a = { '\u{2764}': 1 };\n"
    );
    assert_eq!(
        fmt("constant a = { '🚀': 1 };\n"),
        "constant a = { 🚀: 1 };\n"
    );
}

/// A line is measured in the columns it takes on screen. Two strings of
/// 30 Han characters are 81 characters on the line, which fits in 100,
/// but 141 columns, which doesn't: counted in characters, the list
/// would stay on one line twice as wide as the margin.
#[test]
fn a_line_is_as_wide_as_it_shows() {
    let one = "一".repeat(30);
    let two = "二".repeat(30);
    let line = format!("constant a = ['{one}', '{two}'];\n");
    assert!(line.chars().count() < 100);
    assert_eq!(
        fmt(&line),
        format!("constant a = [\n    '{one}',\n    '{two}',\n];\n")
    );
    // The same characters in ASCII fit, so nothing else broke it.
    let ascii = format!(
        "constant a = ['{}', '{}'];\n",
        "a".repeat(30),
        "b".repeat(30)
    );
    assert_eq!(fmt(&ascii), ascii);
}

/// `>=` straight after a type argument list is the list's `>` and then
/// `=`: the lexer joins them, and the parser splits them again. The
/// trees are in `corpus/ok/bindings.sk8` and `corpus/ok/types.sk8`.
#[test]
fn a_type_argument_list_closes_before_an_equals_sign() {
    let text = "type Lookup<$Value>= Map<string,$Value>;\n\
                constant tags: Map<string,string>=Map();\n\
                constant nested: Map<string, Map<string,string>>=Map();\n\
                constant atLeast = count>=3;\n";
    let expected = "type Lookup<$Value> = Map<string, $Value>;\n\
                    constant tags: Map<string, string> = Map();\n\
                    constant nested: Map<string, Map<string, string>> = Map();\n\
                    constant atLeast = count >= 3;\n";
    assert_eq!(fmt(text), expected);
    assert_eq!(meaning(text), meaning(expected));
}

#[test]
fn files_with_errors_are_refused() {
    assert!(format("constant a = ;").is_err());
}

#[test]
fn every_corpus_file_is_stable_and_keeps_its_comments() {
    insta::glob!("../../../corpus/ok", "*.sk8", |path| {
        let text = std::fs::read_to_string(path).unwrap();
        let once = fmt(&text);
        let twice = fmt(&once);
        assert_eq!(once, twice, "formatting must be idempotent");
        let comments = |s: &str| {
            skate_syntax::parse(s)
                .syntax_node()
                .descendants_with_tokens()
                .filter(|e| e.kind() == skate_syntax::SyntaxKind::COMMENT)
                .count()
        };
        assert_eq!(comments(&text), comments(&once), "comments must survive");
        insta::assert_snapshot!(once);
    });
}

#[test]
fn formatting_never_changes_meaning() {
    insta::glob!("../../../corpus/ok", "*.sk8", |path| {
        let text = std::fs::read_to_string(path).unwrap();
        let formatted = fmt(&text);
        assert_eq!(
            meaning(&text),
            meaning(&formatted),
            "formatting changed the meaning of {}",
            path.display()
        );
    });
}

/// A list of one was reported as exploding onto its own lines. It
/// doesn't now, and nothing pinned that, so this does -- for every kind
/// of list, because the printer treats them alike and a regression in
/// one would be a regression in all.
#[test]
fn a_list_of_one_stays_on_its_line() {
    for text in [
        "constant a = (value: integer): integer => value;\n",
        "constant b = compute(value);\n",
        "constant c = [value];\n",
        "constant d = { id: value };\n",
        "constant e = items.map((item: Item): string => item.name);\n",
        "constant f = (callback: (item: Item) => string): string => callback(first);\n",
        "constant g = emptyList($Item);\n",
        "constant h = (one: integer = 1): integer => one;\n",
        "type K = { only: integer };\n",
    ] {
        assert_eq!(fmt(text), text, "a list of one was reformatted");
    }
}

/// The other half of that rule: a list too long for the line breaks one
/// item to a line and gains a trailing comma, so adding an item is a
/// one-line diff.
#[test]
fn a_list_too_long_for_the_line_breaks_with_a_trailing_comma() {
    assert_eq!(
        fmt(
            "constant two = (first: integer, secondParameterWithAVeryLongName: string, third: SomeLongTypeNameHere): integer => first;\n"
        ),
        "constant two = (\n    first: integer,\n    secondParameterWithAVeryLongName: string,\n    third: SomeLongTypeNameHere,\n): integer => first;\n"
    );
}

#[test]
fn rewrites() {
    assert_eq!(
        fmt("constant f = (x) => {\n    return x;\n};\n"),
        "constant f = (x) => x;\n"
    );
    assert_eq!(
        fmt("constant f = (x) => { return { id: x }; };"),
        "constant f = (x) => ({ id: x });\n"
    );
    assert_eq!(
        fmt("constant f = () => {\n    return failure(NotFound({ id }));\n};\n"),
        "constant f = () => {\n    fail NotFound({ id });\n};\n"
    );
    assert_eq!(
        fmt("constant o = { 'id': 1, 'content-type': 'x', \"class\": \"card\" };"),
        "constant o = { id: 1, 'content-type': 'x', class: 'card' };\n"
    );
    assert_eq!(fmt("constant a = [1, 2, 3,];"), "constant a = [1, 2, 3];\n");
    assert_eq!(
        fmt("constant q = sql   `SELECT {id}`;"),
        "constant q = sql`SELECT {id}`;\n"
    );
}

/// A lambda whose expression body doesn't fit breaks after `=>` before
/// it splits a parameter list that would fit on the line: two lines, not
/// four. Each case beside it is a nearest wrong answer: a parameter list
/// too long for one line still splits, and a body that opens its own
/// block (`match`, a template over several lines) stays on the `=>` line.
#[test]
fn an_expression_body_breaks_after_the_arrow_first() {
    let short_parameters = "constant respond = (request: Request, response: Response, context: Context): Response => pages.dispatch(request, response, context);\n";
    assert_eq!(
        fmt(short_parameters),
        "constant respond = (request: Request, response: Response, context: Context): Response =>\n    pages.dispatch(request, response, context);\n"
    );
    let fits = "constant short = (a: integer): integer => a + 1;\n";
    assert_eq!(fmt(fits), fits);
    let long_parameters = "constant long = (firstParameter: integer, secondParameter: integer, thirdParameter: integer): integer => firstParameter + secondParameter;\n";
    assert_eq!(
        fmt(long_parameters),
        "constant long = (\n    firstParameter: integer,\n    secondParameter: integer,\n    thirdParameter: integer,\n): integer => firstParameter + secondParameter;\n"
    );
    let block = "constant label = (payment: Card | Cash, extra: string, more: string): string => match (payment) {\n    Card => 'c',\n    else => 'x',\n};\n";
    assert_eq!(fmt(block), block);
    let object = "export constant main = (): {\n    integers: string,\n    floats: string,\n    decimals: string,\n    quotients: string,\n    widths: string,\n} => ({\n    integers: integers(17, 5),\n    floats: floats(7.5, 2.0),\n    decimals: decimals(10.50, 0.25),\n    quotients: quotients(10.00, 4, 2.00, 3),\n    widths: widths(24, 8),\n});\n";
    assert_eq!(fmt(object), object);
    let native = "export constant slice = (\n    self: $Item[],\n    start: integer,\n    end: integer = self.length,\n): $Item[] => native;\n";
    assert_eq!(fmt(native), native);
    let template = "constant page = (title: string, heading: string, more: string): Html => html`\n    <h1>{title}</h1>\n`;\n";
    assert_eq!(fmt(template), template);
}

/// A call that hugs its last argument, too long for the next line, breaks
/// inside that argument and stays on the `=>` line with the parameters
/// together: `=> Request({`. Its nearest wrong answers: one that fits on
/// the next line goes there whole; a lambda argument printed as an
/// expression doesn't hug; a block lambda does.
#[test]
fn a_call_that_hugs_its_argument_stays_on_the_arrow_line() {
    assert_eq!(
        fmt(
            "constant sent = (headers: Headers): Request => Request({ method: 'POST', url: Url({ scheme: 'http', host: 'example.test', port: 80 }), headers: headers });\n"
        ),
        "constant sent = (headers: Headers): Request => Request({\n    method: 'POST',\n    url: Url({ scheme: 'http', host: 'example.test', port: 80 }),\n    headers: headers,\n});\n"
    );
    // A call that fits on the next line goes there whole, rather than
    // breaking its object over three lines.
    let fits_next = "export constant Circle.fromDiameter = (diameter: decimal): Circle =>\n    Circle({ radius: diameter / 2.0 });\n";
    assert_eq!(fmt(fits_next), fits_next);
    assert_eq!(
        fmt(
            "constant mapped = (items: integer[]): string[] => items.map((item) => { return `{item} and some more text to make it long enough`; });\n"
        ),
        "constant mapped = (items: integer[]): string[] =>\n    items.map((item) => `{item} and some more text to make it long enough`);\n"
    );
    assert_eq!(
        fmt(
            "constant looped = (items: integer[]): integer => items.reduce(0, (total, item) => { constant next = total + item; return next; });\n"
        ),
        "constant looped = (items: integer[]): integer => items.reduce(0, (total, item) => {\n    constant next = total + item;\n    return next;\n});\n"
    );
}

/// A chain of three calls or more that doesn't fit: one call per line,
/// and a chain that starts from a type's name keeps its first call
/// there. The witnesses: the same chain fitting stays on one line, two
/// calls keep the layout they had, and a chain from a value breaks
/// before its first call.
#[test]
fn a_long_method_chain_puts_each_call_on_its_own_line() {
    let long = "constant rules = Validator.create(NewEntry).require('/name', (entry) => entry.name.length > 0, 'blank').require('/message', (entry) => entry.message.length > 0, 'blank');\n";
    assert_eq!(
        fmt(long),
        "constant rules = Validator.create(NewEntry)\n    .require('/name', (entry) => entry.name.length > 0, 'blank')\n    .require('/message', (entry) => entry.message.length > 0, 'blank');\n"
    );
    let short = "constant tidy = Text.create(x).trim().lower();\n";
    assert_eq!(fmt(short), short);
    let from_value = "constant names = entries.filter((entry) => entry.name.length > 0).map((entry) => entry.name.trim()).join(', ');\n";
    assert_eq!(
        fmt(from_value),
        "constant names = entries\n    .filter((entry) => entry.name.length > 0)\n    .map((entry) => entry.name.trim())\n    .join(', ');\n"
    );
}

/// A record body that breaks doesn't split the type's short header: its
/// `<…>` stays on the `type` line. The witness is a body too long for
/// one line, which used to break `<$Context>` onto three lines too; a
/// header too long by itself still breaks.
#[test]
fn a_long_record_body_keeps_the_type_header_on_one_line() {
    assert_eq!(
        fmt(
            "type Routes<$Context> = { methods: string[], handlers: ((request: string, context: $Context) => string)[] };\n"
        ),
        "type Routes<$Context> = {\n    methods: string[],\n    handlers: ((request: string, context: $Context) => string)[],\n};\n"
    );
    let header = "type Table<$FirstVeryLongParameterName, $SecondVeryLongParameterName, $ThirdVeryLongParameterName> = { a: integer };\n";
    assert_eq!(
        fmt(header),
        "type Table<\n    $FirstVeryLongParameterName,\n    $SecondVeryLongParameterName,\n    $ThirdVeryLongParameterName,\n> = { a: integer };\n"
    );
}

/// An alias's function type that breaks doesn't split the header
/// either: its parameters go one per line, as a function's do. The
/// witness is `@skate.http`'s `Handler`, which broke `<$Context>` onto
/// three lines and kept the function type on one.
#[test]
fn a_long_alias_function_type_keeps_the_type_header_on_one_line() {
    assert_eq!(
        fmt(
            "type Handler<$Context> = (request: Request, response: Response, context: $Context) => Result<Response, Error>;\n"
        ),
        "type Handler<$Context> = (\n    request: Request,\n    response: Response,\n    context: $Context,\n) => Result<Response, Error>;\n"
    );
}

/// A record or array last, after simple arguments, hugs: the call's line
/// ends at its `{` or `[` and the literal breaks inside. The witnesses:
/// after an argument with a call in it, each argument keeps its own line;
/// and when even `send(…, {` doesn't fit, it falls back to one argument
/// per line.
#[test]
fn a_record_or_array_last_hugs_after_simple_arguments() {
    assert_eq!(
        fmt(
            "constant reply = send('https://api.example.com/v1/payments', { method: 'POST', retries: 3, label: 'payment' });\n"
        ),
        "constant reply = send('https://api.example.com/v1/payments', {\n    method: 'POST',\n    retries: 3,\n    label: 'payment',\n});\n"
    );
    assert_eq!(
        fmt(
            "constant ok = check(Regex.hostname, ['localhost', 'xn--bcher-kva.example', 'example.com.', '-a.com', 'under_score']);\n"
        ),
        "constant ok = check(Regex.hostname, [\n    'localhost',\n    'xn--bcher-kva.example',\n    'example.com.',\n    '-a.com',\n    'under_score',\n]);\n"
    );
    assert_eq!(
        fmt(
            "constant same = assertEqual(readLog().map((entry) => entry.message), ['debug: entries read: 1', 'debug: more']);\n"
        ),
        "constant same = assertEqual(\n    readLog().map((entry) => entry.message),\n    ['debug: entries read: 1', 'debug: more'],\n);\n"
    );
    assert_eq!(
        fmt(
            "constant reply = send('https://api.example.com/v1/payments/with/a/very/long/path/that/goes/on/and/on', { a: 1 });\n"
        ),
        "constant reply = send(\n    'https://api.example.com/v1/payments/with/a/very/long/path/that/goes/on/and/on',\n    { a: 1 },\n);\n"
    );
}

/// A block holding only comments lays out like one holding statements:
/// `{`, the comments indented on their own lines, `}`. It used to print
/// the comment straight after `{`, which a second run then moved after
/// `{}`, and the hard line it carried broke the condition before it.
/// The witnesses: an `else if` block, one whose condition only just
/// fits beside a long comment, blank lines between comments, and a
/// comment after `{` on its line.
#[test]
fn a_block_holding_only_a_comment_keeps_it_inside() {
    for text in [
        "constant pick = (n: integer): string => {\n    if (n == 1) {\n        // nothing to do\n    }\n    return 'small';\n};\n",
        "constant pick = (n: integer): string => {\n    if (n > 1) {\n        return 'big';\n    } else if (n == 1) {\n        // nothing to do\n    }\n    return 'small';\n};\n",
        "constant pick = (name: string, count: integer): string => {\n    if (count > 1) {\n        return 'many';\n    } else if (name == 'widget' || count == 1) {\n        // a single widget is counted with the others, further down, after the rest of them\n    }\n    return 'other';\n};\n",
        "constant noop = (): void => {\n    // first\n    // second\n\n    // after a blank line\n};\n",
        "constant noop = (): void => { // nothing\n};\n",
    ] {
        assert_eq!(fmt(text), text, "a block of comments was reformatted");
        assert_eq!(fmt(&fmt(text)), text, "the second run moved it");
    }
}

/// A comment after a block's last statement stays at the statements'
/// indentation, and so does one after a match's last arm: each used to
/// be printed at the `}`'s.
#[test]
fn a_comment_before_a_closing_brace_stays_indented() {
    for text in [
        "constant pick = (n: integer): string => {\n    if (n == 1) {\n        compute();\n        // after\n    }\n    return 'small';\n};\n",
        "constant pick = (n: integer): string => {\n    compute();\n\n    // after a blank line\n};\n",
        "constant label = (x: integer): string => match (x) {\n    1 => 'one',\n    else => 'other',\n    // more later\n};\n",
    ] {
        assert_eq!(fmt(text), text, "a closing comment was moved");
        assert_eq!(fmt(&fmt(text)), text, "the second run moved it");
    }
}

/// Every other pair of brackets holding only comments, or comments
/// after its last item, keeps them inside, indented: a record type, an
/// array, a record, an argument list and a parameter list. They used to
/// be printed straight after the opener, or at the closer's indentation.
#[test]
fn a_comment_inside_brackets_stays_inside() {
    for text in [
        "type Empty = {\n    // nothing yet\n};\n",
        "constant things = [\n    // none yet\n];\n",
        "constant record = {\n    // none yet\n};\n",
        "constant called = compute(\n    // no arguments\n);\n",
        "constant run = (\n    // no parameters\n): integer => 1;\n",
        "constant listed = [\n    1,\n    // more later\n];\n",
        "constant record = {\n    id: 1,\n    // more later\n};\n",
        "type User = {\n    id: integer,\n    // more later\n};\n",
        "constant called = compute(\n    first,\n    // more later\n);\n",
    ] {
        assert_eq!(fmt(text), text, "a comment inside brackets was moved");
        assert_eq!(fmt(&fmt(text)), text, "the second run moved it");
    }
    // An argument list that would hug its last argument lists its
    // arguments instead, so the comment has a line inside.
    let hugged = "constant called = items.map((item) => item.name\n    // more later\n);\n";
    let listed = "constant called = items.map(\n    (item) => item.name,\n    // more later\n);\n";
    assert_eq!(fmt(hugged), listed);
    assert_eq!(fmt(listed), listed);
}

/// A binary operator after a call that breaks over several lines stays
/// on the call's last line with its right operand when they fit there:
/// `) ?? panic('git');`. Its nearest wrong answers: a call that fits on
/// its line keeps it and breaks after the operator instead, and a chain
/// of operators too long for its line still breaks after each one.
#[test]
fn an_operator_after_a_broken_call_stays_on_its_last_line() {
    let text = "constant run = (): string => {\n    constant found = find(['alpha', 'beta', 'gamma', 'delta', 'epsilon'], 'the name wanted, at some length') ?? panic('git');\n    return found;\n};\n";
    assert_eq!(
        fmt(text),
        "constant run = (): string => {\n    constant found = find(\n        ['alpha', 'beta', 'gamma', 'delta', 'epsilon'],\n        'the name wanted, at some length',\n    ) ?? panic('git');\n    return found;\n};\n"
    );
    let call_fits = "constant found = find(['alpha', 'beta', 'gamma'], 'wanted') ?? panic('a message long enough to break the line');\n";
    assert_eq!(
        fmt(call_fits),
        "constant found = find(['alpha', 'beta', 'gamma'], 'wanted') ??\n    panic('a message long enough to break the line');\n"
    );
    let chain = "constant ready = firstConditionHolds(value) && secondConditionHolds(value) && thirdConditionHolds(value);\n";
    assert_eq!(
        fmt(chain),
        "constant ready = firstConditionHolds(value) && secondConditionHolds(value) &&\n    thirdConditionHolds(value);\n"
    );
    let longer = "constant ready = firstConditionHoldsForTheGivenValue(value) && secondConditionHoldsForTheGivenValue(value) && third(value);\n";
    assert_eq!(
        fmt(longer),
        "constant ready = firstConditionHoldsForTheGivenValue(value) &&\n    secondConditionHoldsForTheGivenValue(value) &&\n    third(value);\n"
    );
    // Every operator after the broken call stays on its last line when
    // they all fit there.
    let sum = "constant part = bytes(`a template long enough to break the call that holds it, over several lines`) + contents + bytes('end');\n";
    assert_eq!(
        fmt(sum),
        "constant part = bytes(\n    `a template long enough to break the call that holds it, over several lines`,\n) + contents + bytes('end');\n"
    );
}

/// A comment above a statement doesn't break the statement's first
/// line: it used to be printed inside the operator's group, whose line
/// it ended, so `first ?? panic('a');` came out over two lines.
#[test]
fn a_comment_above_a_statement_leaves_its_line_alone() {
    for text in [
        "constant run = (): void => {\n    // a comment before\n    first ?? panic('a');\n    // and another\n    save('out.bin', 'replace', bytes('one;')) ?? panic('saved');\n};\n",
        "constant listed = [\n    // the first\n    first ?? 'none',\n];\n",
    ] {
        assert_eq!(fmt(text), text, "a commented statement was reformatted");
    }
}

/// A comment on its own line starts a line wherever the layout has got
/// to: printed straight after `= `, it took the trailing comment waiting
/// for the end of that line into it (`constant x = // two // one`), one
/// comment where there were two, in the other order.
#[test]
fn a_comment_on_its_own_line_after_a_trailing_one_stays_on_its_own_line() {
    let text = "constant x = // one\n    // two\n    1;\n";
    let once = "constant x = // one\n// two\n1;\n";
    assert_eq!(fmt(text), once);
    assert_eq!(fmt(once), once);
    let text = "constant f = (\n    a: integer = // one\n    // two\n    1,\n): integer => a;\n";
    let once = "constant f = (\n    a: integer = // one\n    // two\n    1,\n): integer => a;\n";
    assert_eq!(fmt(text), once);
}
