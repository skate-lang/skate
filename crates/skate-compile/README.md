# skate-compile

Compiles the checked IR (from `skate-semantics`) to bytecode
(`skate-bytecode`). It never reads a syntax tree.

- Generic bodies stay polymorphic. Functions with explicit type
  parameters (`$Row: type`) are instantiated once per list of types
  they're called with, found through a worklist from every other
  function.
- Emission is a destination-driven tree walk with fixed registers for
  locals and stacked temporaries.
- A liveness pass moves a local at its last use instead of copying it,
  so values changed in loops stay unique (`Options { moves: false }`
  turns this off, for measurements and bisecting).

`skate build --emit listing` writes the disassembly (a listing).
