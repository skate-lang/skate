# Control flow

<!-- fragment: statements with no enclosing function -->
```sk8
if (user.active == false) {
    return response.setStatus(Status.forbidden);
} else if (user.locked) {
    return response.redirect('/unlock');
}
return response.setStatus(Status.notFound) if (post == null);    // postfix if
constant label = (count > 0) ? 'some' : 'none';                 // ternary
constant badge = match (status) {                               // match as an expression
    'paid' | 'refunded' => 'green',
    'pending' => 'amber',
    else => 'grey',
};
for (constant order in orders) {
    continue if (order.cancelled);
    total += order.amount;
}
```

- **No truthiness.** Logic uses `&&` and `||`; there's no `!`: write `x == false`.
- **Postfix `if`** guards a single `return`, `fail`, `continue`, `break`, or call that never returns (such as `panic(…)`). It has no `else`, and can't guard an assignment.
- **Ternary:** the condition is in parentheses, and ternaries don't nest.
- **`match`** is exhaustive, with `else =>` as the catch-all and its arms (each a pattern, `=>`, and a result) are separated by commas. There's no `switch`.
  - An arm can list several types or literals with `|`. Literal types can form unions, so `'paid' | 'refunded'` is simply the type that holds either value.
  - As a statement, its arms are blocks. As an expression, every arm is an expression, or a block that ends by leaving (`return`, `fail`, `break`, or `continue`; E0520 otherwise). So an arm can log before it leaves: `else => { context.log('warning', 'no user'); return response.setStatus(Status.notFound); },`.
- **`defer <statement>;`** runs the statement when its block ends: `defer db.rollback();`, `defer file.close();`. It runs on every way out of the block: the block's end, `return`, a failure passed on by `try`, `break`, and `continue`. The newest `defer` runs first.
  - The whole statement runs then, and sees values as they are at that point. There's no way to cancel a `defer`. If a cleanup should sometimes be skipped, put the condition in the statement: `defer if (kept == false) { remove(path); }`.
  - A deferred statement can't itself leave the block: `return`, `fail`, `try`, `break`, and `continue` in it are E0521. A deferred `Result` is E0518, so a deferred cleanup can't fail.
  - It can't be a declaration (E0522).
  - It doesn't run on a panic, which ends the request.
  - You can use `defer` only inside a function body.
- **Loops:** `for (constant x in iterable)` (anything with an `@iterate` hook, a function that the language calls for you) and `while (condition)`. There is no C-style `for`, `do … while`, or `loop`. There are no ranges yet (`0..3` is E0010): to count, use `while`; for an array's positions, use `enumerate()` ([*Collections and lookup*](collections.md)).
- **Compound assignment** is `+=`, `-=`, `*=`, and `%=`. **There is no `/=`** (E0347): `integer / integer` is a `decimal`, so it could never work on the commonest number type. Write `x = x.divideWhole(2)` for a whole number, or `x = x / 2` for a `decimal` or `float`. There is no `++` or `--`.
