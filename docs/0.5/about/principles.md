# Design principles

1. **Explicit over implicit: no magic.** Behaviour is visible in the code in front of you. Implicit behaviour exists only where it can't change meaning (safe defaults), and can be overridden explicitly.
2. **Compact everyday code through composition, not accumulation.** Common patterns should be short (PHP's `??` is the model), built from a small set of primitives that combine, not from special-case syntax.
3. **Strict first, loosen later.** When in doubt, a rule starts strict. Loosening a rule never breaks existing code.
4. **Least surprise: no grammar gotchas.** Code works the way a reader expects. A syntactic restriction must earn its place through meaning, safety or a genuine ambiguity, never parser convenience alone.
5. **No rules whose only purpose is hygiene.** Strictness is for meaning and safety; good practice belongs in documentation.
6. **Diagnostics are a feature.** Every error says what's wrong, where and why, and suggests a fix, with code where possible.
7. **One way to do each thing**, enforced by the compiler where it matters and by the formatter otherwise.
8. **Don't build it until it's needed, but don't rule it out**: reserve words and leave room in the grammar.
9. **A small, fixed set of built-in names.** Adding a built-in later could break existing code, so new helpers live in importable standard-library files.
10. **A small surface.** Every name a user must learn is a cost: a command, a function, a type, a signature, a keyword. Each job gets one name, and a variation of the job is a flag or a parameter on it, not a sibling name. A family whose names follow one pattern (`fromSeconds`, `fromMilliseconds`) counts as one name, and familiarity from another language doesn't justify two words for one idea (so `length` counts text, arrays, maps and sets alike). Two names are justified when the jobs differ in purpose, not only in degree: `skate check` validates, lints and formats, with flags to narrow it, while `request.decodeJson` and `request.decodeForm` stay two because they read different formats and fail differently.
11. **Familiar first, novel only with a reason.** PHP, TypeScript and Python are the main reference points.
