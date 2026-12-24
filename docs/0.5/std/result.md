# @skate.result

Built in: never imported.

Needs no [grants](../tools/grants.md).

The built-in `Result` type's companion: the abstract [`Error`](#Error) that
every error type extends.

**On this page:** [Errors](#errors)

**All names:** [`Error`](#Error)

`Result`, `ok`, `failure`, `try` and `fail` are built into the
language ([*Errors*](../language/errors.md)); the error types the
standard library's own operations give are `@skate.errors`'s.

## Errors {#errors}

### Error {#Error}

```sk8
type Error = {
    getter message: string,
}
```

What every error is: a type that extends `Error` has a `message`,
usually a getter worked out from its fields, which says what went
wrong for a person to read.

Source: `packages/skate/result.sk8`
