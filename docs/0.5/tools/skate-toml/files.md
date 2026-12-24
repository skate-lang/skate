# [files]

- **`[files]`**: The files the program may open while it runs, for every profile. With none, it opens no file at all. An entry that ends in `/` is a folder and everything in it. Any other entry is one file. Relative entries start at the profile's `workingDirectory`.
- **`[profiles.<name>.files]`**: Files this profile may also open, such as a development scratch folder. Added to the top-level `[files] read` and `write`.
- **`[scripts.<name>.files]`**: Files this script may also open, added to `[files]` and the profile's own when it runs.

An entry is one file (`'guestbook.sqlite'`), or a folder that ends in `/` (`'uploads/'`). A folder entry covers everything in the folder, by whole names: `'uploads/'` never covers `uploads2/`. Relative entries start at the profile's [`workingDirectory`](profiles.md#workingDirectory), and under `skate test` at the running test's own folder ([`skate test`](../test.md)). A folder isn't granted because it's the `workingDirectory`. A profile adds its own entries under `[profiles.<name>.files]`, and never removes any.

**A folder entry doesn't reach a name in it that starts with `.`** (`.env`, `.git/`, `.htpasswd`), at any depth, for reading, writing, inspecting, or listing (`File.list` leaves such names out). Such files are often deployed by accident beside what a folder should serve. To reach one, write an entry that names it: `'public/.well-known/'` for what's in that folder, or `'public/.env'` for one file. The error for a refused path names that line.

**Refused** (E0703):

- an empty entry, or the same entry twice;
- `~`, `..`, `./` at the start, or `\`;
- a `*` or `?` (a folder covers what a pattern would; a narrower `*` is possible later);
- `/proc`, `/sys`, and `/dev`;
- **`'/'` and `'./'`**, the whole disk and the whole working directory, which would make the list say nothing.

A path written in `skate.toml` as a setting (the server's socket, `workingDirectory`, the [`[daemon]`](daemon.md) files) needs no entry: the setting is the declaration. The folder that an entry names belongs to the deployment. A program may make it when the folder that holds it is there, but never remove it.

**`skate check` reads the paths written in the code** against every profile's list (E0719): a database file, and a path written in a `FileReader.open`, `File.read`, `FileWriter.open`, `File.write`, `File.remove`, `File.list`, `File.inspect`, `File.createFolder`, `File.createTemporaryFolder`, `File.move`, or `File.copy` ([*Files*](../../std/io.md#files)). Each needs an entry:

- Reading needs `read` or `write`.
- Writing and removing need `write`.
- Listing a folder needs a folder entry that is the folder or holds it.
- Inspecting a path needs its file's entry, or such a folder entry.
- Making a folder, or a temporary one in it, needs such a folder entry under `write`.
- A move needs `write` on both its paths.
- A copy needs `read` or `write` on its `from`, and `write` on its `to`.

The fix adds the line, but a person must review it, so `skate check --write` never allows a file. [*Files*](../permissions.md#files) says what the program sees when a path isn't listed. Every path that the standard library opens is checked in one place, and the standard library can't build with a way round that check.

**On this page:** [`read`](#read) · [`write`](#write)

## read {#read}

Files and folders the program may read: `'templates/'`, `'/etc/ssl/certs/internal-ca.pem'`. A database listed here is opened for reading only, and never created. A profile's list adds to this one.

- **Value:** A list of text, each a file, or a folder ending in `/`: `['guestbook.sqlite', 'uploads/']`.
- **Default:** `[]`
- **Where:** `[files]`, `[profiles.<name>.files]`, and `[scripts.<name>.files]`. Optional in a profile you declare.

```toml
[files]
read = ['guestbook.sqlite', 'uploads/']
```

## write {#write}

Files and folders the program may read, create, change, and delete: `'guestbook.sqlite'`, `'uploads/'`. A database's entry covers SQLite's own files beside it (`-journal`, `-wal`, `-shm`). A profile's list adds to this one.

- **Value:** A list of text, each a file, or a folder ending in `/`: `['guestbook.sqlite', 'uploads/']`.
- **Default:** `[]`
- **Where:** `[files]`, `[profiles.<name>.files]`, and `[scripts.<name>.files]`. Optional in a profile you declare.

```toml
[files]
write = ['guestbook.sqlite', 'uploads/']
```
