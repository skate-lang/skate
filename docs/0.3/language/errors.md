# Errors

<!-- fragment: lines from different files, shown together -->
```sk8
type Id<$Entity> = { value: integer };                                    // a phantom parameter

export constant loadUser = (db: Database, id: Id<User>): Result<User, NotFound | DatabaseError> => {
    constant user = try db.fetchOneOrNull(User, sql`SELECT * FROM users WHERE id = {id}`);
    return ok(user ?? fail NotFound({ reason: `no user {id.value}` }));
};
constant user = try loadUser(db, id);                                     // pass the failure on
constant name = user.nickname ?? user.email;                              // fall back
constant config = loadConfig() ?? panic('config missing');                // a bug, not an error
fail InvalidId({ id }) if (id < 1);                                       // an expected failure
constant answered = route.handle(context).catch((error) => ok(response.answer(error)));
```

- **Errors are values** of type `Result<T, E>`; there are no exceptions (**provisional**). Error types extend the built-in abstract `Error`, which requires a `message` getter: `failed.message`. `@skate.errors` provides `SimpleError` for one-off errors, and the errors the language's own operations produce, such as `OutOfRange`. **A function names the errors its caller handles one by one**, as a union of concrete types (`Result<User, NotFound | Disabled>`), and **says `Error` where every failure is treated alike**, as a web handler's are when each becomes a status code: `Result<Response, Error>`. `try` passes on any error into an `Error`.
- `ok(value)` and `failure(error)` build `Result`s. Returning a bare value from a function that returns a `Result` is an error. **A `Result<void, E>` function may end without a `return`**, and that is success: `return ok();` is needed only to finish early. **`fail e`** is short for `return failure(e)`. **`panic`** is a standard function returning `never`. `Result<T, never>` is just `T`.
- **`try expr`** passes a failure on to the caller (its errors must fit the caller's error union). It applies only to the expression it prefixes: `(try loadUser(id)).email` (**provisional**).
- **`??`** (chainable): when the left side is `null` or a failed `Result`, the right side is used. It can be a value, a `never` expression, or `return`/`fail`/`panic`/`continue`/`break`. On a `Result`, only control flow is allowed; recover with `.catch`.
- **`.catch((error) => …)`** returns `ok(…)` to recover or `failure(…)` to fail differently.
- **`tryMap`** takes a callback returning a `Result`, and stops at the first failure (**provisional**). It has no siblings yet: a `try` version of every function would be a name per variation, so `tryFilter`, `tryReduce` and `tryFind` wait **(later)** for one mechanism that covers them all.
- **Error return traces:** the runtime records each step a failure takes (`try`, `fail`, `??`, `.catch`) and shows them in the development profile's error pages, logs and test failures. A failure made while handling another (`?? fail`, a `.catch` that fails) continues the handled one's trace, so the trace shows the whole path. `?? panic(…)` keeps the failure as the panic's cause, trace included; `?? continue` and `?? break` drop it.
- **Panics** stop the code with a stack trace: `panic(…)`, integer overflow (every sized type), division by zero, writing past an array's end, a failed write through `[ ]`, and running out of the time or memory it's allowed. What a panic ends, and what's closed after it, depends on how the code runs ([*How Skate code runs*](../tools/how-skate-code-runs.md)).
