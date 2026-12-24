# @skate.map

Built in: never imported.

Needs no [permissions](../tools/permissions.md).

Maps: the `self` functions of `Map<$Key, $Value>`. A map holds
entries that you look up by key, in the order they were added.

**On this page:** [Functions and constants](#functions-and-constants)

**All names:** [`Map.has`](#Map.has) · [`Map.keys`](#Map.keys) · [`Map.length`](#Map.length) · [`Map.remove`](#Map.remove) · [`Map.set`](#Map.set) · [`Map.values`](#Map.values)

`Map(…)`, `map[key]`, `map.lookup(key)`, and `for` are built into
the language
([*Collections and lookup*](../language/collections.md)). `set` and
`remove` take a `mutable` map.

## Functions and constants {#functions-and-constants}

### Map.length {#Map.length}

```sk8
property length = (self: Map<$Key, $Value>): integer
```

The number of entries.

### Map.has {#Map.has}

```sk8
constant has = (self: Map<$Key, $Value>, key: $Key): boolean
```

Whether there's an entry for `key`.

### Map.set {#Map.set}

```sk8
constant set = (self: mutable Map<$Key, $Value>, key: $Key, value: $Value): void
```

Sets the entry for `key`, adding it at the end if it's new.

### Map.remove {#Map.remove}

```sk8
constant remove = (self: mutable Map<$Key, $Value>, key: $Key): void
```

Removes the entry for `key`, if there is one.

### Map.keys {#Map.keys}

```sk8
property keys = (self: Map<$Key, $Value>): Iterator<$Key>
```

The keys, in insertion order.

### Map.values {#Map.values}

```sk8
property values = (self: Map<$Key, $Value>): Iterator<$Value>
```

The values, in insertion order.

Source: `packages/skate/map.sk8`
