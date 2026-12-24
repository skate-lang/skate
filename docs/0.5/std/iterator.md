# @skate.iterator

Built in: never imported.

Needs no [permissions](../tools/permissions.md).

Iterators: the `self` functions of `Iterator<$Item>`, which gives
items one at a time, in order, as a map's `keys` does.

**On this page:** [Functions and constants](#functions-and-constants)

**All names:** [`Iterator.toArray`](#Iterator.toArray)

`for` is built into the language
([*Collections and lookup*](../language/collections.md)).

## Functions and constants {#functions-and-constants}

### Iterator.toArray {#Iterator.toArray}

```sk8
constant toArray = (self: Iterator<$Item>): $Item[]
```

The items that are left, in order, as an array:
`prices.keys.toArray()`.

Source: `packages/skate/iterator.sk8`
