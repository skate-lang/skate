/**
 * Tree-sitter grammar for Skate, for editor highlighting and structure.
 *
 * It mirrors the hand-written parser in crates/skate-syntax but is
 * deliberately more permissive: the real parser reports mistakes, this one
 * only has to find the structure of valid code (the shared corpus in
 * corpus/ok must parse without errors).
 */

const PREC = {
  ternary: 2,
  or: 4,
  and: 6,
  equality: 8,
  relational: 10,
  coalesce: 12,
  additive: 14,
  multiplicative: 16,
  unary: 18,
  postfix: 19,
  call: 20,
};

const commaSep = (rule) => optional(seq(rule, repeat(seq(',', rule)), optional(',')));
const commaSep1 = (rule) => seq(rule, repeat(seq(',', rule)), optional(','));

module.exports = grammar({
  name: 'skate',

  extras: ($) => [/\s/, $.comment],

  externals: ($) => [$._template_chars],

  word: ($) => $.identifier,

  conflicts: ($) => [
    [$.binding_pattern, $._primary_type],
    [$.shorthand_property_pattern, $.field_declaration],
    [$.binding_pattern, $.union_type],
    [$.block, $.object],
    [$._pattern, $.type_variable_type],
    [$.rest_pattern, $._expression],
    [$._pattern, $._expression],
    [$._pattern, $._primary_type],
    [$.object_pattern, $.object],
    [$.object_pattern, $.record_type],
    [$.array_pattern, $.array],
    [$.shorthand_property_pattern, $.shorthand_property],
    [$.match_statement, $._expression],
    [$.getter_declaration, $._property_name],
    [$.setter_declaration, $._property_name],
    [$.privacy, $._property_name],
  ],

  rules: {
    // A `#!` first line is a comment read by the operating system, so a
    // script can be run directly (`#!/usr/bin/env skate-run`).
    source_file: ($) => seq(optional($.hashbang), repeat($._statement)),

    hashbang: (_) => token(seq('#!', /[^\n]*/)),

    comment: (_) => token(seq('//', /[^\n]*/)),

    // A name is letters from any script (UAX #31), or emoji: a
    // pictograph or flag letter, then more, with the skin tones,
    // joiners, variation selectors and tags that build one emoji. The
    // compiler judges which ones it refuses (compatibility forms,
    // invisible letters, emoji Unicode doesn't list, letters beside
    // emoji); the grammar only colours, so it takes them all.
    identifier: (_) =>
      /[_\p{XID_Start}][\p{XID_Continue}]*|[\p{Extended_Pictographic}\p{Regional_Indicator}][\p{Extended_Pictographic}\p{Regional_Indicator}\p{Emoji_Modifier}\p{Cf}\uFE0F]*/,
    type_variable: (_) =>
      /\$([_\p{XID_Start}][\p{XID_Continue}]*|[\p{Extended_Pictographic}\p{Regional_Indicator}][\p{Extended_Pictographic}\p{Regional_Indicator}\p{Emoji_Modifier}\p{Cf}\uFE0F]*)/,
    hook_name: (_) => /@[A-Za-z_][A-Za-z0-9_]*/,

    number: (_) =>
      token(
        choice(
          /0x[0-9a-fA-F_]+/,
          /0o[0-7_]+/,
          /0b[01_]+/,
          /[0-9][0-9_]*(\.[0-9][0-9_]*)?/,
        ),
      ),

    string: ($) =>
      choice(
        seq("'", repeat(choice(token.immediate(prec(1, /[^'\\\n]+/)), $.escape_sequence)), "'"),
        seq('"', repeat(choice(token.immediate(prec(1, /[^"\\\n]+/)), $.escape_sequence)), '"'),
      ),

    escape_sequence: (_) =>
      token.immediate(seq('\\', choice(/[\\'"ntr]/, /u\{[0-9a-fA-F]+\}/))),

    // In templates only \`, \{ and \\ are escapes; other backslashes are text.
    template_escape: (_) => token.immediate(seq('\\', /[`{\\]/)),

    true: (_) => 'true',
    false: (_) => 'false',
    null: (_) => 'null',

    // ---------------------------------------------------------------
    // Statements
    // ---------------------------------------------------------------

    _statement: ($) =>
      choice(
        $.import_declaration,
        $.type_declaration,
        $.binding_declaration,
        $.expression_statement,
        $.assignment_statement,
        $.if_statement,
        $.for_statement,
        $.while_statement,
        $.defer_statement,
        $.match_statement,
      ),

    import_declaration: ($) =>
      seq('import', field('path', $.import_path), $.import_list, ';'),

    // `lib.users`, or a package: `@skate.http`, `@acme.billing.stripe`
    import_path: ($) =>
      seq(
        choice(field('namespace', $.hook_name), $.identifier),
        repeat(seq('.', $.identifier)),
      ),

    import_list: ($) => seq('[', commaSep($.import_item), ']'),

    import_item: ($) => seq(choice($.identifier, $.hook_name), optional($.rename)),

    rename: ($) => seq('as', $.identifier),

    type_declaration: ($) =>
      seq(
        optional('export'),
        'type',
        field('name', alias($.identifier, $.type_identifier)),
        optional($.type_parameters),
        optional($.extends_clause),
        '=',
        field('value', $._type),
        ';',
      ),

    type_parameters: ($) => seq('<', commaSep1($.type_parameter), '>'),

    // `$Item`, or `$Meta = {}` with a default.
    type_parameter: ($) => seq($.type_variable, optional(seq('=', field('default', $._type)))),

    extends_clause: ($) => seq('extends', $._type, repeat(seq(',', $._type))),

    binding_declaration: ($) =>
      seq(
        optional('export'),
        // `property` is a keyword only here; elsewhere it's a name.
        choice('constant', 'mutable', 'property'),
        field('pattern', $._declaration_pattern),
        optional($.type_annotation),
        '=',
        field('value', $._expression),
        ';',
      ),

    _declaration_pattern: ($) => choice($._pattern, $.associated_name),

    // `Circle.fromDiameter` in an associated declaration
    associated_name: ($) =>
      seq(alias($.identifier, $.type_identifier), '.', alias($.identifier, $.property_identifier)),

    expression_statement: ($) => seq($._expression, optional($.postfix_if), ';'),

    match_statement: ($) => $.match_expression,

    postfix_if: ($) => seq('if', $.condition),

    assignment_statement: ($) =>
      seq(
        field('target', $._expression),
        field('operator', choice('=', '+=', '-=', '*=', '/=', '%=')),
        field('value', $._expression),
        ';',
      ),

    if_statement: ($) =>
      prec.right(
        seq(
          'if',
          $.condition,
          $.block,
          optional(seq('else', choice($.if_statement, $.block))),
        ),
      ),

    condition: ($) => seq('(', $._expression, ')'),

    for_statement: ($) =>
      seq(
        'for',
        '(',
        choice('constant', 'mutable'),
        $._pattern,
        'in',
        $._expression,
        ')',
        $.block,
      ),

    while_statement: ($) => seq('while', $.condition, $.block),

    defer_statement: ($) => seq('defer', $._statement),

    block: ($) => seq('{', repeat($._statement), '}'),

    // ---------------------------------------------------------------
    // Patterns
    // ---------------------------------------------------------------

    _pattern: ($) =>
      choice($.identifier, $.hook_name, $.type_variable, $.object_pattern, $.array_pattern),

    object_pattern: ($) =>
      seq('{', commaSep(choice($.shorthand_property_pattern, $.rest_pattern)), '}'),

    shorthand_property_pattern: ($) =>
      seq($._property_name, optional($.rename)),

    array_pattern: ($) => seq('[', commaSep(choice($._pattern, $.rest_pattern)), ']'),

    rest_pattern: ($) => seq('...', $.identifier),

    // `admin: Admin` in a match arm, a condition, or after `is`
    binding_pattern: ($) => seq($.identifier, ':', $._type),

    // ---------------------------------------------------------------
    // Types
    // ---------------------------------------------------------------

    _type: ($) => choice($._primary_type, $.union_type),

    _primary_type: ($) =>
      choice(
        alias($.identifier, $.type_identifier),
        $.generic_type,
        $.applied_type,
        $.record_type,
        $.array_type,
        $.function_type,
        $.parenthesized_type,
        $.type_variable_type,
        $.meta_type,
        $.string,
        $.number,
        $.true,
        $.false,
        $.null,
      ),

    generic_type: ($) => prec(1, seq(alias($.identifier, $.type_identifier), $.type_arguments)),

    type_arguments: ($) => seq('<', commaSep1($._type), '>'),

    // `opaque(s64)`: a name applied to types in parentheses. The name
    // isn't a keyword -- the checker decides which names mean anything
    // here -- so this mirrors `generic_type` with round brackets.
    applied_type: ($) =>
      prec(1, seq(alias($.identifier, $.type_identifier), $.applied_type_arguments)),

    // `commaSep`, not `commaSep1`: the compiler's grammar allows an
    // empty list here and refuses it with a diagnostic (E0426, `opaque`
    // hides exactly one type), which reads better than a parse error.
    // The two parsers have to agree on what *parses*.
    applied_type_arguments: ($) => seq('(', commaSep($._type), ')'),

    record_type: ($) =>
      seq(
        '{',
        commaSep(choice($.field_declaration, $.getter_declaration, $.setter_declaration)),
        '}',
      ),

    // `getter label: string = (self) => …`, or a required getter with no
    // function. `getter` is a keyword only at the start of an entry, so a
    // field may still be called `getter`.
    getter_declaration: ($) =>
      seq(
        optional($.privacy),
        'getter',
        field('name', $._property_name),
        $.type_annotation,
        optional(seq('=', field('value', $._expression))),
      ),

    // `setter sku = (sku) => …`: what runs when the member above it is
    // assigned. A keyword only at the start of an entry, as `getter` is.
    setter_declaration: ($) =>
      seq('setter', field('name', $._property_name), optional(seq('=', field('value', $._expression)))),

    // `private`: the member is hidden outside its type's file.
    privacy: (_) => 'private',

    // `theme: string = 'light'`: a default is what the field has when
    // it's left out.
    field_declaration: ($) =>
      seq(
        optional($.privacy),
        field('name', choice($._property_name, $.hook_name)),
        optional($.type_annotation),
        optional(seq('=', field('default', $._expression))),
      ),

    array_type: ($) => prec(PREC.postfix, seq($._primary_type, '[', ']')),

    union_type: ($) => prec.left(seq($._type, '|', $._type)),

    function_type: ($) => prec.right(seq($.parameter_list, '=>', $._type)),

    parenthesized_type: ($) => seq('(', $._type, ')'),

    type_variable_type: ($) => prec.right(seq($.type_variable, optional(seq('extends', $._type)))),

    meta_type: ($) => prec.right(seq('type', optional(seq('extends', $._type)))),

    type_annotation: ($) => seq(':', optional('mutable'), $._type),

    // ---------------------------------------------------------------
    // Expressions
    // ---------------------------------------------------------------

    _expression: ($) =>
      choice(
        $.identifier,
        $.type_variable,
        $.number,
        $.string,
        $.true,
        $.false,
        $.null,
        $.template_literal,
        $.parenthesized_expression,
        $.lambda_expression,
        $.object,
        $.array,
        $.match_expression,
        $.unary_expression,
        $.binary_expression,
        $.is_expression,
        $.ternary_expression,
        $.call_expression,
        $.member_expression,
        $.index_expression,
        $.return_expression,
        $.fail_expression,
        $.break_expression,
        $.continue_expression,
      ),

    parenthesized_expression: ($) => seq('(', $._expression, ')'),

    unary_expression: ($) =>
      prec(PREC.unary, seq(field('operator', choice('-', 'try', '!')), field('operand', $._expression))),

    binary_expression: ($) => {
      const table = [
        [PREC.or, '||', prec.left],
        [PREC.and, '&&', prec.left],
        [PREC.equality, choice('==', '!='), prec.left],
        [PREC.relational, choice('<', '<=', '>', '>='), prec.left],
        [PREC.coalesce, '??', prec.right],
        [PREC.additive, choice('+', '-'), prec.left],
        [PREC.multiplicative, choice('*', '/', '%'), prec.left],
        // `string | null` passed as a type argument
        [PREC.ternary, '|', prec.left],
      ];
      return choice(
        ...table.map(([precedence, operator, assoc]) =>
          assoc(
            precedence,
            seq(
              field('left', $._expression),
              field('operator', operator),
              field('right', $._expression),
            ),
          ),
        ),
      );
    },

    is_expression: ($) =>
      prec.left(
        PREC.relational,
        seq($._expression, 'is', choice($.binding_pattern, $._type)),
      ),

    ternary_expression: ($) =>
      prec.right(
        PREC.ternary,
        seq(
          field('condition', $._expression),
          '?',
          field('consequence', $._expression),
          ':',
          field('alternative', $._expression),
        ),
      ),

    call_expression: ($) =>
      prec(PREC.call, seq(field('function', $._expression), field('arguments', $.arguments))),

    arguments: ($) =>
      seq(
        '(',
        commaSep(choice($._expression, $.named_argument, $.spread_element, $.type_argument)),
        ')',
      ),

    // A record type passed as an argument: `Json.decode(type { id: integer }[], text)`.
    type_argument: ($) => seq('type', $._type),

    named_argument: ($) => seq(field('name', $.identifier), '=', field('value', $._expression)),

    member_expression: ($) =>
      prec(
        PREC.postfix,
        seq(
          field('object', $._expression),
          choice('.', '?.'),
          field('property', $._property_name),
        ),
      ),

    index_expression: ($) =>
      prec(
        PREC.postfix,
        seq(
          field('object', $._expression),
          optional('?.'),
          '[',
          optional(field('index', $._expression)),
          ']',
        ),
      ),

    lambda_expression: ($) =>
      prec.right(
        seq(
          field('parameters', $.parameter_list),
          optional(seq(':', field('return_type', $._type))),
          '=>',
          field('body', choice(prec.dynamic(1, $.block), $._expression)),
        ),
      ),

    parameter_list: ($) => seq('(', commaSep($.parameter), ')'),

    parameter: ($) =>
      seq(
        $._pattern,
        optional($.rename),
        optional($.type_annotation),
        // `$Context: type = type {}`: a type parameter's default is
        // written as the argument would be.
        optional(seq('=', field('default', choice($._expression, $.type_argument)))),
      ),

    match_expression: ($) =>
      seq('match', '(', field('value', $._expression), ')', '{', commaSep($.match_arm), '}'),

    match_arm: ($) =>
      seq(field('pattern', $._match_pattern), '=>', field('body', choice(prec.dynamic(1, $.block), $._expression))),

    _match_pattern: ($) =>
      choice(
        alias('else', $.else_pattern),
        $.binding_pattern,
        $.array_pattern,
        seq('-', $.number),
        $._type,
      ),

    object: ($) =>
      seq('{', commaSep(choice($.pair, $.shorthand_property, $.spread_element)), '}'),

    pair: ($) =>
      seq(
        field('key', choice($._property_name, $.string)),
        ':',
        field('value', $._expression),
      ),

    shorthand_property: ($) => $._property_name,

    array: ($) => seq('[', commaSep(choice($._expression, $.spread_element)), ']'),

    spread_element: ($) => seq('...', $._expression),

    return_expression: ($) => prec.right(seq('return', optional($._expression))),
    fail_expression: ($) => prec.right(seq('fail', optional($._expression))),
    break_expression: (_) => 'break',
    continue_expression: (_) => 'continue',

    // Field and member names may be keywords: `routes.match`, `{ class: … }`.
    // Each alternative is aliased here, so `property_identifier` is
    // always a **leaf** -- the shape tree-sitter-javascript and
    // TypeScript produce, and the one every editor's queries are
    // written against. It used to be aliased at each call site instead,
    // which left it wrapping an `identifier` in five positions and a
    // leaf in `associated_name`, so a query author couldn't tell which
    // they faced and `highlights.scm` wrote three patterns twice.
    _property_name: ($) =>
      choice(
        alias($.identifier, $.property_identifier),
        alias(
          choice(
            'match', 'type', 'is', 'in', 'as', 'if', 'else', 'for', 'while', 'return', 'fail',
            'break', 'continue', 'import', 'export', 'constant', 'mutable', 'extends', 'try',
            'true', 'false', 'null', 'class', 'new', 'public', 'private', 'protected', 'final',
            'async', 'await', 'typeof', 'where', 'discard', 'elseif', 'elif', 'getter', 'setter',
          ),
          $.property_identifier,
        ),
      ),

    // ---------------------------------------------------------------
    // Template literals: `text`, sql`…`, html`…` with {interpolations}
    // and {$placeholders}. Template text is scanned by src/scanner.c so
    // that whitespace and `//` inside it aren't taken as extras.
    // ---------------------------------------------------------------

    // The label may be separated from the backtick (`sql `…``): nothing
    // else can follow a name that way.
    template_literal: ($) =>
      seq(
        optional(field('label', $.identifier)),
        field('start', $.template_start),
        optional($.template_content),
        '`',
      ),

    template_start: (_) => '`',

    template_content: ($) =>
      repeat1(
        choice(
          alias($._template_chars, $.template_fragment),
          alias($.template_escape, $.escape_sequence),
          $.template_placeholder,
          $.template_interpolation,
        ),
      ),

    template_placeholder: (_) =>
      token(
        seq(
          '{$',
          /[_\p{XID_Start}][\p{XID_Continue}]*|[\p{Extended_Pictographic}\p{Regional_Indicator}][\p{Extended_Pictographic}\p{Regional_Indicator}\p{Emoji_Modifier}\p{Cf}\uFE0F]*/,
          '}',
        ),
      ),

    template_interpolation: ($) => seq('{', $._expression, '}'),
  },
});
