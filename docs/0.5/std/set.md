# @skate.set

Built in: never imported.

Needs no [permissions](../tools/permissions.md).

Sets: the `self` functions of `Set<$Item>`. A set holds each item
once, in the order they were added.

**On this page:** [Functions and constants](#functions-and-constants)

**All names:** [`Set.add`](#Set.add) · [`Set.difference`](#Set.difference) · [`Set.has`](#Set.has) · [`Set.intersection`](#Set.intersection) · [`Set.length`](#Set.length) · [`Set.remove`](#Set.remove) · [`Set.union`](#Set.union) · [`Set.values`](#Set.values)

`Set(…)` and `for` are built into the language
([*Collections and lookup*](../language/collections.md)). `add` and
`remove` take a `mutable` set. `union`, `intersection`, and
`difference` return a new one.

## Functions and constants {#functions-and-constants}

### Set.length {#Set.length}

```sk8
property length = (self: Set<$Item>): integer
```

The number of items.

### Set.has {#Set.has}

```sk8
constant has = (self: Set<$Item>, item: $Item): boolean
```

Whether `item` is in the set.

### Set.add {#Set.add}

```sk8
constant add = (self: mutable Set<$Item>, item: $Item): void
```

Adds an item at the end, unless it's there already.

### Set.remove {#Set.remove}

```sk8
constant remove = (self: mutable Set<$Item>, item: $Item): void
```

Removes an item, if it's there.

### Set.union {#Set.union}

```sk8
constant union = (self: Set<$Item>, other: Set<$Item>): Set<$Item>
```

The items of both sets, this set's first.

### Set.intersection {#Set.intersection}

```sk8
constant intersection = (self: Set<$Item>, other: Set<$Item>): Set<$Item>
```

The items in both sets, in this set's order.

### Set.difference {#Set.difference}

```sk8
constant difference = (self: Set<$Item>, other: Set<$Item>): Set<$Item>
```

The items not in `other`, in this set's order.

### Set.values {#Set.values}

```sk8
property values = (self: Set<$Item>): Iterator<$Item>
```

The items, in insertion order.

Source: `packages/skate/set.sk8`
