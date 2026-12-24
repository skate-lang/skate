# What's settled, and what isn't

This page describes Skate as currently designed. Skate is young, so this document will change, and parts of it describe features that don't exist yet. The [status](#status) section at the end says which parts are settled.

## Status markers {#markers}

**Status markers.** Text with no marker is decided. **(provisional)** means decided, but may be revised once there is real Skate code to judge it by. **(later)** means adopted in principle but not built yet.

## Status {#status}

**Provisional** (may change once real Skate code exists): errors as values; `try` for passing failures on; `fail`; `else if`; `string` as `Text<{}>`; what an interpolation does depending on its value's type; fractional literals defaulting to `decimal`; unions of a single primitive kind; operator hooks that can't fail; named arguments only on direct calls; automatic `Data`; no shadowing; nominal records with structural unions; the `tryMap` family; the concurrency model.

**Not designed yet:** hooks for types you don't own; stored data that no longer decodes after a reload; background jobs; compiled mode's memory model; calling native libraries. [`planned-features.md`](planned-features.md) lists what's planned and what's being considered.
