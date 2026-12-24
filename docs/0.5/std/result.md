# @skate.result

Built in: never imported.

Needs no [permissions](../tools/permissions.md).

The abstract [`Error`](#Error) that every error type extends, for use with the
built-in `Result` type.

**On this page:** [Errors](#errors)

**All names:** [`Error`](#Error)

`Result`, `ok`, `failure`, `try`, and `fail` are built into the
language ([*Errors*](../language/errors.md)). The error types that
the standard library's own operations give are in `@skate.errors`.

## Errors {#errors}

### Error {#Error}

```sk8
type Error = {
    getter message: string,
}
```

The type that every error extends. It has a `message`, which says
what went wrong, for a person to read. The `message` is usually a
getter that's worked out from the error's fields.

Source: `packages/skate/result.sk8`
