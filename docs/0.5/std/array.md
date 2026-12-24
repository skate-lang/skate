# @skate.array

Built in: never imported.

Needs no [permissions](../tools/permissions.md).

Arrays: the `self` functions of `$Item[]`, an ordered list of items
of one type: `entries.map((entry) => entry.title)`.

**On this page:** [Functions and constants](#functions-and-constants)

**All names:** [`$Item[].enumerate`](#$Item[].enumerate) · [`$Item[].every`](#$Item[].every) · [`$Item[].filter`](#$Item[].filter) · [`$Item[].find`](#$Item[].find) · [`$Item[].findIndex`](#$Item[].findIndex) · [`$Item[].has`](#$Item[].has) · [`$Item[].indexOf`](#$Item[].indexOf) · [`$Item[].insert`](#$Item[].insert) · [`$Item[].lastIndexOf`](#$Item[].lastIndexOf) · [`$Item[].length`](#$Item[].length) · [`$Item[].map`](#$Item[].map) · [`$Item[].pop`](#$Item[].pop) · [`$Item[].push`](#$Item[].push) · [`$Item[].reduce`](#$Item[].reduce) · [`$Item[].remove`](#$Item[].remove) · [`$Item[].shift`](#$Item[].shift) · [`$Item[].slice`](#$Item[].slice) · [`$Item[].some`](#$Item[].some) · [`$Item[].sort`](#$Item[].sort) · [`$Item[].tryMap`](#$Item[].tryMap) · [`string[].join`](#string[].join)

Literals, `items[index]`, spreads, and `for` are built into the
language ([*Collections and lookup*](../language/collections.md)).
`push`, `pop`, `shift`, `insert`, and `remove` change an array in
place, so they take a `mutable` one. Every other function, `sort`
included, returns a new array or another value, and leaves the array
as it was.

## Functions and constants {#functions-and-constants}

### $Item[].length {#$Item[].length}

```sk8
property length = (self: $Item[]): integer
```

The number of items.

### $Item[].map {#$Item[].map}

```sk8
constant map = (self: $Item[], transform: (item: $Item) => $Result): $Result[]
```

Each item transformed, in order.

### $Item[].filter {#$Item[].filter}

```sk8
constant filter = (self: $Item[], keep: (item: $Item) => boolean): $Item[]
```

The items `keep` returns `true` for, in order.

### $Item[].reduce {#$Item[].reduce}

```sk8
constant reduce = (self: $Item[], combine: (total: $Total, item: $Item) => $Total, initial: $Total): $Total
```

The items combined in order, starting with `initial`:
`prices.reduce((total, price) => total + price, 0)`.

### $Item[].enumerate {#$Item[].enumerate}

```sk8
constant enumerate = (self: $Item[]): { index: integer, item: $Item }[]
```

Each item with its index, counted from 0, in order:
`for (constant { index, item } in names.enumerate())`. A number for
people, such as a line number, is `index + 1`.

### $Item[].find {#$Item[].find}

```sk8
constant find = (self: $Item[], matches: (item: $Item) => boolean): $Item | null
```

The first item `matches` returns `true` for, or `null`. (If the
items can be `null` themselves, `findIndex` tells the two apart.)

### $Item[].findIndex {#$Item[].findIndex}

```sk8
constant findIndex = (self: $Item[], matches: (item: $Item) => boolean): integer | null
```

The index of the first item `matches` returns `true` for, or `null`.

### $Item[].indexOf {#$Item[].indexOf}

```sk8
constant indexOf = (self: $Item[], item: $Item): integer | null
```

The index of the first item equal to `item`, or `null`.

### $Item[].lastIndexOf {#$Item[].lastIndexOf}

```sk8
constant lastIndexOf = (self: $Item[], item: $Item): integer | null
```

The index of the last item equal to `item`, or `null`.

### $Item[].has {#$Item[].has}

```sk8
constant has = (self: $Item[], item: $Item): boolean
```

Whether an item equals `item`.

### $Item[].some {#$Item[].some}

```sk8
constant some = (self: $Item[], test: (item: $Item) => boolean): boolean
```

Whether `test` returns `true` for any item (`false` when empty).

### $Item[].every {#$Item[].every}

```sk8
constant every = (self: $Item[], test: (item: $Item) => boolean): boolean
```

Whether `test` returns `true` for every item (`true` when empty).

### $Item[].tryMap {#$Item[].tryMap}

```sk8
constant tryMap = (self: $Item[], transform: (item: $Item) => Result<$Result, $Error>): Result<$Result[], $Error>
```

Each item transformed. The first failure stops this, and is the
result: `try ids.tryMap((id) => readEntry(id))`.

### string[].join {#string[].join}

```sk8
constant join = (self: string[], separator: string): string
```

The texts with `separator` between them: `['a', 'b'].join(', ')` is
`'a, b'`.

### $Item[].slice {#$Item[].slice}

```sk8
constant slice = (self: $Item[], start: integer, end: integer = self.length): $Item[]
```

The items from `start` up to (not including) `end`, as a new array.
An `end` past the last item stops there, and a negative index
panics.

### $Item[].sort {#$Item[].sort}

```sk8
constant sort = (self: $Item[], compare: ((a: $Item, b: $Item) => Ordering) | null = null): $Item[]
```

The items in order, as a new array. Equal items keep their order.
The array itself is left as it was, so to sort a binding, write
`items = items.sort()`. Numbers and strings sort on their own.
Anything else needs `compare`, which says whether `a` comes before
`b`: `products.sort((a, b) => a.price.compare(b.price))`.

### $Item[].push {#$Item[].push}

```sk8
constant push = (self: mutable $Item[], item: $Item): void
```

Adds an item at the end.

### $Item[].pop {#$Item[].pop}

```sk8
constant pop = (self: mutable $Item[]): $Item | null
```

Takes the last item out and returns it, or `null` when there's none.

### $Item[].shift {#$Item[].shift}

```sk8
constant shift = (self: mutable $Item[]): $Item | null
```

Takes the first item out and returns it, or `null` when there's
none.

### $Item[].insert {#$Item[].insert}

```sk8
constant insert = (self: mutable $Item[], index: integer, item: $Item): void
```

Adds an item before `index` (`length` adds it at the end). An index
past the end panics.

### $Item[].remove {#$Item[].remove}

```sk8
constant remove = (self: mutable $Item[], index: integer): $Item
```

Takes the item at `index` out and returns it. An index past the end
panics.

Source: `packages/skate/array.sk8`
