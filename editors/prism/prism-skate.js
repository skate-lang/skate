// Skate for Prism: registers `Prism.languages.skate`, with `sk8` as an
// alias. Load it after Prism, as a script or with `require`.
//
// Text templates (`` `…{interpolation}…` ``) are tokenized here. A
// template labelled `html` or `xml`, `sql`, or `regex` is tokenized as
// markup, SQL, or a regular expression when that Prism language is
// loaded, with its interpolations, `{$name}` placeholders and escapes put
// back as Skate tokens: see `embedTemplates` below.
(function (Prism) {
	// A name: letters from any script, or emoji only. Letters follow
	// UAX #31 (`XID_Start`, `XID_Continue`), approximated as Unicode
	// property escapes, so every pattern using them has the `u` flag.
	var CONTINUE = '\\p{L}\\p{Nl}\\p{Mn}\\p{Mc}\\p{Nd}\\p{Pc}';
	var LETTERS = '[\\p{L}\\p{Nl}_][' + CONTINUE + ']*';
	var EMOJI = '[\\p{Extended_Pictographic}\\p{Regional_Indicator}]' +
		'[\\p{Extended_Pictographic}\\p{Regional_Indicator}\\p{Emoji_Modifier}\\p{Cf}\\uFE0F]*';
	var NAME = '(?:' + LETTERS + '|' + EMOJI + ')';

	// `\b` is ASCII-only, even with the `u` flag, so `for` would match
	// inside `éfor`. A word starts where the character before it can't
	// continue a name (and isn't a `$` or `@` sigil or a `.`), which Prism
	// takes as a `lookbehind` group: the first group, matched but not
	// part of the token. It ends where no name character follows.
	var START = '(^|[^' + CONTINUE + '$@.])';
	var END = '(?![' + CONTINUE + '])';

	// The language's words, as `crates/skate-syntax` lexes them: the
	// test checks these lists against the lexer's table.
	var KEYWORDS = [
		'as', 'break', 'constant', 'continue', 'defer', 'else', 'export',
		'extends', 'fail', 'false', 'for', 'if', 'import', 'in', 'is', 'match',
		'mutable', 'null', 'return', 'true', 'try', 'type', 'while'
	];
	var RESERVED = [
		'async', 'await', 'class', 'discard', 'elif', 'elseif', 'final', 'new',
		'private', 'protected', 'public', 'typeof', 'where'
	];
	var BUILTIN_TYPES = [
		'string', 'integer', 'float', 'decimal', 'boolean', 'void', 'never',
		's8', 's16', 's32', 's64', 'u8', 'u16', 'u32', 'u64', 'f32', 'f64',
		'Result', 'Map', 'Set', 'Iterator', 'Text', 'Data', 'Self'
	];

	function words(list) {
		return '(?:' + list.join('|') + ')';
	}

	function word(list) {
		return { pattern: RegExp(START + words(list) + END, 'u'), lookbehind: true };
	}

	// Text before a name that the name ends: a declaration's keyword.
	function after(prefix) {
		return '((?:^|[^' + CONTINUE + '$@.])' + prefix + ')';
	}

	var NOT_KEYWORD = '(?!' + words(KEYWORDS.concat(RESERVED)) + END + ')';

	// A template, up to its closing backtick. A regular expression can't
	// count, so interpolations are matched to a fixed depth: an
	// interpolation holds code, whose braces and templates hold code one
	// level down, and below the last level a `{` or a backtick in an
	// interpolation can't be matched, so the outer template is left
	// untokenized rather than ended in the wrong place. Each alternative
	// starts with a different character, and a comment runs to the end of
	// its line and no shorter, so a failed match never backtracks far.
	var DEPTH = 5;

	function code(depth) {
		var parts = [
			'\\/\\/[^\\n]*(?![^\\n])',
			'\\/(?!\\/)',
			"'(?:\\\\.|[^'\\\\\\n])*'",
			'"(?:\\\\.|[^"\\\\\\n])*"',
			'[^{}`\'"/]'
		];
		if (depth > 0) {
			parts.push('\\{(?:' + code(depth - 1) + ')*\\}');
			parts.push(template(depth - 1));
		}
		return parts.join('|');
	}

	var PLACEHOLDER = '\\{\\$' + NAME + '\\}';

	// An interpolation, `{expr}`; `{$name}` is a placeholder instead.
	function matchInterpolation(depth) {
		return '\\{(?!' + PLACEHOLDER.slice(2) + ')(?:' + code(depth) + ')*\\}';
	}

	function template(depth) {
		return '`(?:\\\\[\\s\\S]|[^\\\\`{]|' + PLACEHOLDER + '|' + matchInterpolation(depth) + ')*`';
	}

	// The even number of backslashes before a `{`, so `\{` is text.
	var UNESCAPED = '((?:^|[^\\\\])(?:\\\\\\\\)*)';

	var skate = {
		'hashbang': {
			pattern: /^#!.*/,
			greedy: true,
			alias: 'comment'
		},
		'doc-comment': {
			pattern: /\/\/[\/!].*/,
			greedy: true,
			alias: 'comment'
		},
		// `/* … */` is an error in Skate (the fix makes it `//` lines),
		// but it's still one comment, not code.
		'comment': {
			pattern: /\/\/.*|\/\*[\s\S]*?(?:\*\/|$)/,
			greedy: true
		},
		'template-string': {
			pattern: RegExp('(?:' + START + NOT_KEYWORD + NAME + '[ \\t]*)?' + template(DEPTH), 'u'),
			lookbehind: true,
			greedy: true,
			inside: {
				'template-label': {
					pattern: /^[^\s`]+/,
					alias: 'function'
				},
				'template-punctuation': {
					pattern: /(^\s*)`|`$/,
					lookbehind: true,
					alias: 'string'
				},
				'interpolation': {
					pattern: RegExp(UNESCAPED + matchInterpolation(DEPTH), 'u'),
					lookbehind: true,
					// The code first, between the interpolation's own
					// braces, so a brace of its own (`{{ a: 1 }.a}`)
					// isn't taken for the interpolation's.
					inside: {
						'interpolation-content': {
							pattern: /(^\{)[\s\S]+(?=\}$)/,
							lookbehind: true
							// `inside` is the Skate grammar, set below.
						},
						'interpolation-punctuation': {
							pattern: /[{}]/,
							alias: 'punctuation'
						}
					}
				},
				'placeholder': {
					pattern: RegExp(UNESCAPED + PLACEHOLDER, 'u'),
					lookbehind: true,
					alias: 'variable'
				},
				'escape': /\\[`{\\]/,
				'string': /[\s\S]+/
			}
		},
		// Plain strings are one line. One left open ends at the line's end,
		// as the lexer reads it, so the next line isn't a string too.
		'string': {
			pattern: /'(?:\\.|[^'\\\r\n])*(?:'|$)|"(?:\\.|[^"\\\r\n])*(?:"|$)/m,
			greedy: true,
			inside: {
				'escape': /\\(?:[\\'"ntr]|u\{[0-9a-fA-F]+\})/
			}
		},
		// `import @skate.html [html];`, `import lib.users [User];`
		'namespace': {
			pattern: RegExp(after('import[ \\t]+') + '@?' + NAME + '(?:\\.' + NAME + ')*', 'u'),
			lookbehind: true,
			inside: {
				'punctuation': /\./
			}
		},
		// `property` is a keyword only where a declaration starts.
		'declaration-keyword': {
			pattern: RegExp(START + 'property(?=\\s+' + NAME + '\\s*=)', 'u'),
			lookbehind: true,
			alias: 'keyword'
		},
		// `constant name = (…) => …`, `constant Type.name = (…) => …` and
		// `property name = (self: Type) => …`. Greedy, so the lookahead sees
		// the whole parameter list, strings and all.
		'function-definition': {
			pattern: RegExp(
				after('(?:constant|mutable|property)\\s+(?:' + NAME + '\\s*\\.\\s*)?') +
				NAME + END +
				'(?=\\s*(?::[^=;]*)?=(?![=>])\\s*(?:\\((?:[^()]|\\([^()]*\\))*\\)\\s*(?::[^;]*?)?=>|\\([ \\t]*\\r?\\n))',
				'u'
			),
			lookbehind: true,
			greedy: true,
			alias: 'function'
		},
		// `type User = …`: the declared name, also when it isn't capitalised.
		'type-definition': {
			pattern: RegExp(after('type\\s+') + NOT_KEYWORD + NAME, 'u'),
			lookbehind: true,
			alias: 'class-name'
		},
		// A record type's computed members: `getter label: string = …` and
		// `setter sku = …`. Elsewhere `getter` and `setter` are names.
		'member-definition': {
			pattern: RegExp(
				START + '(?:getter\\s+' + NAME + '(?=\\s*:)|setter\\s+' + NAME + '(?=\\s*=(?!=)))',
				'u'
			),
			lookbehind: true,
			inside: {
				'keyword': /^(?:getter|setter)/,
				'property': /[\s\S]+/
			}
		},
		'spread': {
			pattern: /\.\.\./,
			alias: 'operator'
		},
		// A name after `.` or `?.`, which may be a keyword (`routes.match`).
		'method': {
			pattern: RegExp('(\\??\\.\\s*)' + NAME + '(?=\\s*\\()', 'u'),
			lookbehind: true,
			alias: 'function'
		},
		'property': [
			{
				pattern: RegExp('(\\??\\.\\s*)' + NAME, 'u'),
				lookbehind: true
			},
			// A keyword as a field name or object key: `{ class: 'card' }`.
			{
				pattern: RegExp(START + words(KEYWORDS.concat(RESERVED).filter(function (w) {
					return w !== 'true' && w !== 'false' && w !== 'null';
				})) + END + '(?=\\s*:)', 'u'),
				lookbehind: true
			}
		],
		'boolean': word(['true', 'false']),
		'keyword': word(KEYWORDS.filter(function (w) {
			return w !== 'true' && w !== 'false';
		})),
		'reserved': {
			pattern: word(RESERVED).pattern,
			lookbehind: true,
			alias: 'keyword'
		},
		// `$Item`, a type variable.
		'type-variable': {
			pattern: RegExp('\\$' + NAME, 'u'),
			alias: 'class-name'
		},
		// `@iterate`, a hook.
		'hook': {
			pattern: RegExp('@' + NAME, 'u'),
			alias: 'function'
		},
		'builtin': word(BUILTIN_TYPES),
		// Types are capitalised by convention, constructors included
		// (`User({ … })`).
		'class-name': {
			pattern: RegExp(START + '\\p{Lu}[' + CONTINUE + ']*', 'u'),
			lookbehind: true
		},
		'function': {
			pattern: RegExp(START + '(?!\\p{Lu})' + NAME + '(?=\\s*\\()', 'u'),
			lookbehind: true
		},
		'number': /\b0x[\da-fA-F_]+\b|\b0o[0-7_]+\b|\b0b[01_]+\b|\b\d[\d_]*(?:\.\d[\d_]*)?\b/,
		'operator': /=>|\?\?|\?\.|[=!<>]=?|&&|\|\||[-+*\/%]=?|[|?]/,
		'punctuation': /[;,:.()[\]{}]/
	};

	skate['template-string'].inside['interpolation'].inside['interpolation-content'].inside = skate;

	Prism.languages.skate = skate;
	Prism.languages.sk8 = skate;

	// The languages embedded in labelled templates, by label.
	var EMBEDDED = { html: 'markup', xml: 'markup', sql: 'sql', regex: 'regex' };

	function text(token) {
		if (typeof token === 'string') return token;
		if (Array.isArray(token)) return token.map(text).join('');
		return text(token.content);
	}

	// A labelled template whose language is loaded is tokenized in that
	// language. Its interpolations, placeholders and escapes are already
	// Skate tokens; each is swapped for a marker the embedded language
	// reads as a plain word, and once that language has tokenized the
	// text, each marker is swapped back for its token wherever it landed:
	// in element text, inside an attribute's value, inside an SQL string.
	// If one can't be found again, the template is left as a text
	// template.
	function embed(token) {
		var parts = token.content;
		if (!Array.isArray(parts) || typeof parts[0] === 'string' || parts[0].type !== 'template-label') return;
		var language = EMBEDDED[text(parts[0])];
		var grammar = language && Prism.languages[language];
		if (!grammar) return;
		var open = -1;
		var close = -1;
		for (var i = 0; i < parts.length; i++) {
			if (typeof parts[i] !== 'string' && parts[i].type === 'template-punctuation') {
				if (open === -1) open = i;
				else close = i;
			}
		}
		if (open === -1 || close === -1) return;

		var body = '';
		var held = [];
		var marker = '___SKATE';
		var source = text(parts.slice(open + 1, close));
		while (source.indexOf(marker) !== -1) marker += '_';
		for (var j = open + 1; j < close; j++) {
			var part = parts[j];
			if (typeof part === 'string' || part.type === 'string') {
				body += text(part);
			} else {
				body += marker + held.length + '___';
				held.push(part);
			}
		}
		var markers = RegExp(marker + '(\\d+)___');
		var found = 0;
		function restore(tokens) {
			var out = [];
			for (var k = 0; k < tokens.length; k++) {
				var piece = tokens[k];
				if (typeof piece === 'string') {
					var split = piece.split(markers);
					for (var m = 0; m < split.length; m++) {
						if (m % 2 === 1) {
							out.push(held[Number(split[m])]);
							found++;
						} else if (split[m]) {
							out.push(split[m]);
						}
					}
				} else {
					piece.content = Array.isArray(piece.content)
						? restore(piece.content)
						: restore([piece.content]);
					if (piece.content.length === 1 && typeof piece.content[0] === 'string') {
						piece.content = piece.content[0];
					}
					out.push(piece);
				}
			}
			return out;
		}
		var tokens = restore(Prism.tokenize(body, grammar));
		if (found !== held.length) return;
		var embedded = new Prism.Token('embedded', tokens, 'language-' + language, body);
		token.content = parts.slice(0, open + 1).concat([embedded], parts.slice(close));
	}

	// Depth first, so a template in an interpolation is embedded before
	// the template holding it moves its interpolation into the embedded
	// tokens. The embedded tokens themselves are another language's and
	// aren't visited.
	function embedTemplates(tokens) {
		for (var i = 0; i < tokens.length; i++) {
			var token = tokens[i];
			if (typeof token === 'string' || !Array.isArray(token.content)) continue;
			embedTemplates(token.content);
			if (token.type === 'template-string') embed(token);
		}
	}

	Prism.hooks.add('after-tokenize', function (env) {
		if (env.grammar === skate) embedTemplates(env.tokens);
	});
}(typeof Prism !== 'undefined' ? Prism : (function () {
	if (typeof require !== 'function') {
		throw new Error('prism-skate: load Prism before this script');
	}
	return require('prismjs');
}())));
