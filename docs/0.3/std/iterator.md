# @skate.iterator

Built in: never imported.

Iterators: the `self` functions of `Iterator<$Item>`, items given one
at a time, in order, such as a map's `keys`.

**On this page:** [Functions and constants](#functions-and-constants)

**All names:** [`Iterator.toArray`](#Iterator.toArray)

Needs no [grants](../tools/grants.md).

`for` is built into the language
([*Collections and lookup*](../language/collections.md)).

## Functions and constants {#functions-and-constants}

### Iterator.toArray {#Iterator.toArray}

```sk8
constant toArray = (self: Iterator<$Item>): $Item[]
```

The items left, in order, as an array: `prices.keys.toArray()`.

Source: `packages/skate/iterator.sk8`
