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
- **Postfix `if`** guards a single `return`, `fail`, `continue`, `break` or call that never returns (such as `panic(…)`). It has no `else`, and can't guard an assignment.
- **Ternary:** the condition is in parentheses, and ternaries don't nest.
- **`match`** is exhaustive, with `else =>` as the catch-all and arms separated by commas. An arm can list alternatives with `|`; since literal types can form unions, `'paid' | 'refunded'` is simply the type holding either value. As a statement, its arms are blocks; as an expression, every arm is an expression, or a block that ends by leaving (`return`, `fail`, `break` or `continue`; E0520 otherwise), so an arm can log on its way out: `else => { context.log('warning', 'no user'); return response.setStatus(Status.notFound); },`. There's no `switch`.
- **`defer <statement>;`** runs the statement when its block ends, on every way out of it (its end, `return`, a failure passed on by `try`, `break`, `continue`), newest first: `defer db.rollback();`, `defer file.close();`. The whole statement runs then, seeing values as they are at that point, so a cleanup that should sometimes be skipped says so itself: `defer if (kept == false) { remove(path); }`; there's no cancelling a `defer`. It can't leave in turn (`return`, `fail`, `try`, `break` and `continue` in it are E0521, and a deferred `Result` is E0518, so a deferred cleanup can't fail), it can't be a declaration (E0522), and it doesn't run on a panic, which ends the request. Only inside a function body.
- **Loops:** `for (constant x in iterable)` (anything with an `@iterate` hook) and `while (condition)`. No C-style `for`, `do … while` or `loop`, and no ranges yet (`0..3` is E0010): a `while` counts, and an array's positions come from `enumerate()` ([*Collections and lookup*](collections.md)). Compound assignment `+=` `-=` `*=` `%=`; **no `/=`** (E0347), because `integer / integer` is a `decimal`, so it could never work on the commonest number type — write `x = x.divideWhole(2)` for a whole number, `x = x / 2` for a `decimal` or `float`. No `++` or `--`.
