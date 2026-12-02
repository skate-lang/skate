# [files]

- **`[files]`**: The files the program may open while it runs, for every profile. With none, it opens no file at all. An entry ending in `/` is a folder and everything in it; any other is one file. Relative entries start at the profile's `workingDirectory`.
- **`[profiles.<name>.files]`**: Files this profile may also open, such as a development scratch folder. Added to the top-level `[files] read` and `write`.
- **`[scripts.<name>.files]`**: Files this script may also open, added to `[files]` and the profile's own when it runs.

An entry is one file (`'guestbook.sqlite'`), or a folder ending in `/` (`'uploads/'`) that covers everything in it by whole names: `'uploads/'` never covers `uploads2/`. **A folder entry doesn't reach a name in it starting with `.`** (`.env`, `.git/`, `.htpasswd`), at any depth, for reading, writing, inspecting or listing (`File.list` leaves such names out), since those are often deployed by accident beside what a folder should serve: an entry that names one reaches it, `'public/.well-known/'` for what's in that folder or `'public/.env'` for one file, and the refusal names that line. Relative entries start at the profile's [`workingDirectory`](profiles.md#workingDirectory), which isn't granted by being it, and under `skate test` at the running test's own folder ([`skate test`](../test.md)). A profile adds its own under `[profiles.<name>.files]`, and never removes any.

**Refused** (E0703): an empty entry, `~`, `..`, `./` at the start, `\`, a `*` or `?` (a folder covers what a pattern would; a narrower `*` is possible later), `/proc`, `/sys` and `/dev`, the same entry twice, and **`'/'` and `'./'`**, the whole disk and the whole working directory, which would make the list say nothing.

A path written in `skate.toml` as a setting (the server's socket, `workingDirectory`, the [`[daemon]`](daemon.md) files) needs no entry: the setting is the declaration. The folder an entry names is the deployment's: a program may make it when its own folder is there, but never remove it.

**`skate check` reads the paths written in the code** against every profile's list (E0719): a database file, and a path written in a `FileReader.open`, `File.read`, `FileWriter.open`, `File.write`, `File.remove`, `File.list`, `File.inspect`, `File.createFolder`, `File.createTemporaryFolder`, `File.move` or `File.copy` ([*Files*](../../std/io.md#files)). Reading needs `read` or `write`, writing and removing need `write`, listing a folder needs a folder entry that is it or holds it, inspecting a path needs its file's entry or such a folder entry, and making a folder, or a temporary one in it, needs such a folder entry under `write`; both paths of a move need `write`, and a copy needs `read` or `write` on its `from` and `write` on its `to`. Its fix adds the line, but needs review, so `skate check --write` never grants a file. What the program sees when a path isn't listed is on [*Files*](../grants.md#files). Every path a native opens goes through one gate in the runtime, and the standard library can't build with a way round it.

**On this page:** [`read`](#read) · [`write`](#write)

## read {#read}

Files and folders the program may read: `'templates/'`, `'/etc/ssl/certs/internal-ca.pem'`. A database listed here is opened for reading only, and never created. A profile's list adds to this one.

- **Value:** A list of text, each a file, or a folder ending in `/`: `['guestbook.sqlite', 'uploads/']`.
- **Default:** `[]`
- **Where:** `[files]`, `[profiles.<name>.files]` and `[scripts.<name>.files]`. Optional in a profile you declare.

```toml
[files]
read = ['guestbook.sqlite', 'uploads/']
```

## write {#write}

Files and folders the program may read, create, change and delete: `'guestbook.sqlite'`, `'uploads/'`. A database's entry covers SQLite's own files beside it (`-journal`, `-wal`, `-shm`). A profile's list adds to this one.

- **Value:** A list of text, each a file, or a folder ending in `/`: `['guestbook.sqlite', 'uploads/']`.
- **Default:** `[]`
- **Where:** `[files]`, `[profiles.<name>.files]` and `[scripts.<name>.files]`. Optional in a profile you declare.

```toml
[files]
write = ['guestbook.sqlite', 'uploads/']
```
