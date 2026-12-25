//! Every setting `skate.toml` knows, with its default and what it does.
//! The parser, the checks, the annotated example and the reference pages
//! ([`crate::reference`]) all come from here, so they can't disagree.

/// What a setting's value is.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Kind {
    /// A path, relative to the file.
    Path,
    /// `'127.0.0.1:8080'` or `'unix:/run/app.sock'`.
    Address,
    /// A whole number of at least 1.
    Count,
    /// A number, or `{ minimum, maximum }`.
    Workers,
    /// `'30s'`, `'500ms'`, `'2m'`, `'1h'`.
    Duration,
    /// `'128MB'`, `'512KB'`, `'1GB'`, `'100B'`.
    Size,
    /// A [`Kind::Duration`], or `{ default, maximum }` of two.
    TimeLimit,
    /// A [`Kind::Size`], or `{ default, maximum }` of two.
    MemoryLimit,
    /// `'debug'`, `'info'`, `'warning'` or `'error'`.
    Level,
    /// `true` or `false`.
    Boolean,
    /// A list of where outbound requests may go:
    /// `['https://api.stripe.com', 'http://localhost:4010']`.
    Destinations,
    /// A list of origins trusted to send requests that change something:
    /// `['https://admin.example.com']`, no wildcards.
    Origins,
    /// Files the program may open while it runs: exact files, and
    /// folders written with a trailing `/`, absolute or relative to the
    /// profile's `workingDirectory`: `['guestbook.sqlite', 'uploads/']`.
    Files,
    /// Programs the program may run: bare names found on `PATH` as it
    /// starts, or absolute paths: `['git', '/usr/bin/convert']`.
    Commands,
    /// The oldest Skate the project runs on: `'0.1'`, `MAJOR.MINOR`.
    SkateVersion,
    /// A folder on the machine the program runs on: absolute, or relative
    /// to the folder holding `skate.toml` (or the `.sk8r`). `~` isn't
    /// expanded, so it's refused.
    Directory,
    /// A file on the machine the program runs on, which the server writes
    /// itself: absolute, or relative to the profile's `workingDirectory`.
    /// It holds an example for the annotated file.
    File(&'static str),
    /// How often the log is rotated: hours that divide a day (`'6h'`),
    /// or whole days (`'1d'`).
    Rotation,
    /// The proxies trusted to say who the client is: addresses, CIDRs
    /// and `'unix'`: `['127.0.0.1', '10.0.0.0/8']`.
    Proxies,
    /// `'x-forwarded-for'` or `'forwarded'`.
    ForwardedHeader,
    /// `'https'` or `'http'`: how clients reach the proxies.
    Scheme,
    /// Clients refused before the program sees them, each a CIDR:
    /// `['203.0.113.7/32', '198.51.100.0/24']`.
    Blocked,
    /// The host names a request may be sent to, as a client writes them
    /// in `Host`, without a port: exact names, addresses, and `*.` for
    /// every subdomain: `['example.com', '*.example.com', '[::1]']`.
    Hosts,
    /// A table of its own settings.
    Table(&'static [Setting]),
}

impl Kind {
    /// What a value of this kind is written as, for the reference: a
    /// sentence of Markdown, with links from a page of `tools/skate-toml/`.
    pub(crate) fn describe(self) -> &'static str {
        match self {
            Kind::Path => "Text: a path, with `/` between folders.",
            Kind::Address => {
                "Text: a TCP address, `'127.0.0.1:8080'`, `'0.0.0.0:80'`, or `'[::1]:8080'`, or a Unix socket, `'unix:/run/app.sock'`."
            }
            Kind::Count => "A whole number, at least 1: `256`.",
            Kind::Workers => {
                "A whole number, at least 1, or a table, `{ minimum = 2, maximum = 16 }`."
            }
            Kind::Duration => {
                "Text: a duration with its unit, more than zero, in either form that a `Duration` is read in ([*A duration as text*](../../std/timestamp.md#duration-text)): `'30s'`, `'500ms'`, `'2m'`, `'1h30m'`, `'14d'`, or `'PT1H'`."
            }
            Kind::Size => {
                "Text: a whole number with its unit, `B`, `KB`, `MB`, or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`."
            }
            Kind::TimeLimit => {
                "Text: a duration with its unit, more than zero, as for any duration ([*A duration as text*](../../std/timestamp.md#duration-text)): `'30s'`. Or a table of two, `{ default = '30s', maximum = '2m' }`."
            }
            Kind::MemoryLimit => {
                "Text: a whole number with its unit, `B`, `KB`, `MB`, or `GB`, each 1024 of the one before: `'128MB'`. Or a table of two, `{ default = '128MB', maximum = '512MB' }`."
            }
            Kind::Level => "Text: `'debug'`, `'info'`, `'warning'`, or `'error'`.",
            Kind::Boolean => "`true` or `false`.",
            Kind::Destinations => {
                "A list of text, each a scheme, a host, and an optional port: `['https://api.stripe.com', 'postgres://db.internal:5433']`."
            }
            Kind::Origins => {
                "A list of text, each a scheme, a host, and an optional port, as a browser writes it in `Origin`, with no wildcards and no path: `['https://admin.example.com']`."
            }
            Kind::Files => {
                "A list of text, each a file, or a folder ending in `/`: `['guestbook.sqlite', 'uploads/']`."
            }
            Kind::Commands => {
                "A list of text, each a program's bare name or its absolute path: `['git', '/usr/bin/convert']`."
            }
            Kind::SkateVersion => "Text: a version, `MAJOR.MINOR`.",
            Kind::Directory => "Text: a folder, absolute or relative, with `/` between folders.",
            Kind::File(_) => {
                "Text: a file, absolute or relative to the profile's [`workingDirectory`](profiles.md#workingDirectory)."
            }
            Kind::Rotation => {
                "Text: hours that divide a day, `'1h'`, `'2h'`, `'3h'`, `'4h'`, `'6h'`, `'8h'`, or `'12h'`, or a whole number of days, `'1d'` or `'7d'`."
            }
            Kind::Proxies => {
                "A list of text, each an address (`'127.0.0.1'`), a CIDR (`'10.0.0.0/8'`, `'fd00::/8'`), or `'unix'`."
            }
            Kind::ForwardedHeader => "Text: `'x-forwarded-for'` or `'forwarded'`.",
            Kind::Scheme => "Text: `'https'` or `'http'`.",
            Kind::Blocked => {
                "A list of text, each a CIDR: `'198.51.100.0/24'`, `'2001:db8:42::/64'`, or one address as `'203.0.113.7/32'` or `'2001:db8::7/128'`."
            }
            Kind::Hosts => {
                "A list of text, each a host name as a browser sends it in `Host`, without the port: a name (`'example.com'`), `*.` and a name for every subdomain of it (`'*.example.com'`), or an address (`'127.0.0.1'`, `'[::1]'`)."
            }
            Kind::Table(_) => "A table of the settings below.",
        }
    }

    /// A value to show for a setting of this kind that has no default to
    /// show, as written in TOML.
    pub(crate) fn example(self) -> String {
        match self {
            Kind::Path => "'scripts/prune.sk8'".to_string(),
            Kind::Address => "'127.0.0.1:8080'".to_string(),
            Kind::Count => "14".to_string(),
            Kind::Workers => "4".to_string(),
            Kind::Duration => "'30s'".to_string(),
            Kind::Size => "'128MB'".to_string(),
            Kind::TimeLimit => "'30s'".to_string(),
            Kind::MemoryLimit => "'128MB'".to_string(),
            Kind::Level => "'info'".to_string(),
            Kind::Boolean => "true".to_string(),
            Kind::Destinations => "['https://api.stripe.com']".to_string(),
            Kind::Origins => "['https://admin.example.com']".to_string(),
            Kind::Files => "['guestbook.sqlite', 'uploads/']".to_string(),
            Kind::Commands => "['git']".to_string(),
            Kind::SkateVersion => format!("'{}'", crate::read_current_minor()),
            Kind::Directory => "'/var/lib/app'".to_string(),
            Kind::File(example) => format!("'{example}'"),
            Kind::Rotation => "'1d'".to_string(),
            Kind::Proxies => "['127.0.0.1']".to_string(),
            Kind::ForwardedHeader => "'x-forwarded-for'".to_string(),
            Kind::Scheme => "'https'".to_string(),
            Kind::Blocked => "['198.51.100.0/24']".to_string(),
            Kind::Hosts => "['example.com']".to_string(),
            Kind::Table(_) => "{}".to_string(),
        }
    }
}

#[derive(Debug)]
pub(crate) struct Setting {
    pub name: &'static str,
    pub kind: Kind,
    /// The default as written in TOML, the `production` profile's for a
    /// profile's setting; `None` when it depends on the machine (said in
    /// `doc`).
    pub default: Option<&'static str>,
    /// The `development` profile's default, where it differs.
    pub development: Option<&'static str>,
    /// What it does, as plain text for a comment in the annotated file
    /// and the first paragraph of its entry in the reference: values in
    /// backticks, lines of at most 72 characters.
    pub doc: &'static str,
    /// What its entry in the reference says beyond `doc`, as Markdown:
    /// the rules too long for a comment. Often empty.
    pub details: &'static str,
}

#[derive(Debug)]
pub(crate) struct Section {
    pub name: &'static str,
    /// What the section is for, as a [`Setting`]'s `doc` is.
    pub doc: &'static str,
    /// What its page in the reference says beyond `doc`, as a
    /// setting's `details` is.
    pub details: &'static str,
    pub settings: &'static [Setting],
}

/// The two profiles that exist without being declared, and have defaults.
pub(crate) const DEVELOPMENT: &str = "development";
pub(crate) const PRODUCTION: &str = "production";

/// A profile's section for `skate serve -d`, which no profile has to
/// write.
pub(crate) const DAEMON: &str = "daemon";

/// A profile's section for the WebSocket connections the server holds.
pub(crate) const WEBSOCKETS: &str = "websockets";

/// A profile's section for the event streams the server holds.
pub(crate) const EVENT_STREAMS: &str = "eventStreams";

const QUEUE: &[Setting] = &[
    Setting {
        name: "capacity",
        kind: Kind::Count,
        default: Some("256"),
        development: None,
        doc: "How many requests may wait for a worker. When the queue is\nfull, a new request is answered at once with 503 Service Unavailable.",
        details: "",
    },
    Setting {
        name: "wait",
        kind: Kind::Duration,
        default: Some("'10s'"),
        development: None,
        doc: "How long a request may wait for a worker. The server answers a request\nthat waited longer with 503, without running it. A timer that falls\ndue and a channel's delivery to a subscriber wait in the same queue\nfor as long as it takes. Neither is refused, because each has to run.",
        details: "",
    },
];

const CONNECTIONS: &[Setting] = &[
    Setting {
        name: "maximum",
        kind: Kind::Count,
        default: Some("1024"),
        development: None,
        doc: "How many connections may be open at once. This counts idle\nconnections, and those with a request waiting or running. At the\nmaximum, the server accepts no more until one closes, and the system\nholds the rest unanswered. Each connection is an open file, so the\nserver checks as it starts that the process may open enough (`ulimit\n-n`).",
        details: "",
    },
    Setting {
        name: "stall",
        kind: Kind::Duration,
        default: Some("'30s'"),
        development: None,
        doc: "How long the server waits for a client to read what it's sending. If\nthe client reads nothing for this long, the server closes the\nconnection.",
        details: "",
    },
];

/// `[scripts.<name>]`: a script `skate run` knows by a short name, built
/// into the `.sk8r` with the app.
pub(crate) const SCRIPTS: &str = "scripts";

/// `[scripts.<name>] entrypoint`: the script's file. Required.
pub(crate) const SCRIPT_ENTRYPOINT: Setting = Setting {
    name: "entrypoint",
    kind: Kind::Path,
    default: None,
    development: None,
    doc: "The script's file, relative to `[project] source`, as `entrypoint` is:\na `.sk8` file that exports `main`. Required.",
    details: "",
};

/// What a declared script may do beyond the program's own permissions, for
/// that script only.
pub(crate) const SCRIPT_SECTIONS: &[Section] = &[
    Section {
        name: "files",
        doc: "Files this script may also open, added to `[files]` and the profile's\nown when it runs.",
        details: "",
        settings: &[READ, WRITE],
    },
    Section {
        name: "network",
        doc: "Where this script may also connect, added to `[network]` and the\nprofile's own when it runs.",
        details: "",
        settings: &[DESTINATIONS],
    },
    Section {
        name: "commands",
        doc: "Programs this script may also run, added to `[commands]` and the\nprofile's own when it runs.",
        details: "",
        settings: &[RUN],
    },
    Section {
        name: DAEMON,
        doc: "Where `skate run -d` keeps this script's files, relative to the\nprofile's `workingDirectory`. Without them, `-d` takes `--log` and\n`--pid-file`. With them, those flags are refused.",
        details: "",
        settings: &[
            Setting {
                name: "logFile",
                kind: Kind::File("/var/log/app/prune.log"),
                default: None,
                development: None,
                doc: "Where the script writes its log and its standard output and error in\nthe background, adding to the end. Its last line says how it ended.",
                details: "",
            },
            Setting {
                name: "pidFile",
                kind: Kind::File("/run/app/prune.pid"),
                default: None,
                development: None,
                doc: "The file that holds the script's process id while it runs. It's\nlocked, so a second launch is refused while the first runs.",
                details: "",
            },
        ],
    },
];

/// The sections at the top of the file: what the program is, the same in
/// every deployment. `[profiles]` is read on its own.
pub(crate) const SECTIONS: &[Section] = &[
    Section {
        name: "project",
        doc: "Where the project's code is, and how large it may be built. The same\nin every profile.",
        details: "",
        settings: &[
            SKATE,
            Setting {
                name: "source",
                kind: Kind::Path,
                default: Some("'src'"),
                development: None,
                doc: "The folder of the project's `.sk8` files, relative to this file.\nImports are resolved from it.",
                details: "",
            },
            Setting {
                name: "entrypoint",
                kind: Kind::Path,
                default: Some("'index.sk8'"),
                development: None,
                doc: "The file `skate serve` starts from, relative to `source`. It exports\n`app`, the `Application` the server serves.",
                details: "",
            },
            BUILD_SIZE,
        ],
    },
    Section {
        name: "network",
        doc: "Where the program may connect, for every profile: HTTP requests and\ndatabases over the network.",
        details: "",
        settings: &[DESTINATIONS],
    },
    Section {
        name: "files",
        doc: "The files the program may open while it runs, for every profile. With\nnone, it opens no file at all. An entry that ends in `/` is a folder\nand everything in it. Any other entry is one file. Relative entries\nstart at the profile's `workingDirectory`.",
        details: "An entry is one file (`'guestbook.sqlite'`), or a folder that ends in `/` (`'uploads/'`). A folder entry covers everything in the folder, by whole names: `'uploads/'` never covers `uploads2/`. Relative entries start at the profile's [`workingDirectory`](profiles.md#workingDirectory), and under `skate test` at the running test's own folder ([`skate test`](../test.md)). A folder isn't granted because it's the `workingDirectory`. A profile adds its own entries under `[profiles.<name>.files]`, and never removes any.\n\n**A folder entry doesn't reach a name in it that starts with `.`** (`.env`, `.git/`, `.htpasswd`), at any depth, for reading, writing, inspecting, or listing (`File.list` leaves such names out). Such files are often deployed by accident beside what a folder should serve. To reach one, write an entry that names it: `'public/.well-known/'` for what's in that folder, or `'public/.env'` for one file. The error for a refused path names that line.\n\n**Refused** (E0703):\n\n- an empty entry, or the same entry twice;\n- `~`, `..`, `./` at the start, or `\\`;\n- a `*` or `?` (a folder covers what a pattern would; a narrower `*` is possible later);\n- `/proc`, `/sys`, and `/dev`;\n- **`'/'` and `'./'`**, the whole disk and the whole working directory, which would make the list say nothing.\n\nA path written in `skate.toml` as a setting (the server's socket, `workingDirectory`, the [`[daemon]`](daemon.md) files) needs no entry: the setting is the declaration. The folder that an entry names belongs to the deployment. A program may make it when the folder that holds it is there, but never remove it.\n\n**`skate check` reads the paths written in the code** against every profile's list (E0719): a database file, and a path written in a `FileReader.open`, `File.read`, `FileWriter.open`, `File.write`, `File.remove`, `File.list`, `File.inspect`, `File.createFolder`, `File.createTemporaryFolder`, `File.move`, or `File.copy` ([*Files*](../../std/io.md#files)). Each needs an entry:\n\n- Reading needs `read` or `write`.\n- Writing and removing need `write`.\n- Listing a folder needs a folder entry that is the folder or holds it.\n- Inspecting a path needs its file's entry, or such a folder entry.\n- Making a folder, or a temporary one in it, needs such a folder entry under `write`.\n- A move needs `write` on both its paths.\n- A copy needs `read` or `write` on its `from`, and `write` on its `to`.\n\nThe fix adds the line, but a person must review it, so `skate check --write` never allows a file. [*Files*](../permissions.md#files) says what the program sees when a path isn't listed. Every path that the standard library opens is checked in one place, and the standard library can't build with a way round that check.",
        settings: &[READ, WRITE],
    },
    Section {
        name: "http",
        doc: "The host names the program answers to, and which other sites' pages\nmay send it requests that change something, for every profile.",
        details: "",
        settings: &[HOSTS, TRUSTED_ORIGINS, BLOCKED_CIDRS],
    },
    Section {
        name: "html",
        doc: "Which other sites a page may load scripts, stylesheets, and frames\nfrom, for every profile.",
        details: "",
        settings: &[RESOURCE_ORIGINS],
    },
    Section {
        name: "commands",
        doc: "The programs that this program may run with `Command`, for every\nprofile. With none, it runs no program at all. Once a listed program\nstarts, it's outside every check that Skate makes: it reads any file\nits user can, and connects anywhere. This list says which programs may\nrun, not what they do.",
        details: "",
        settings: &[RUN],
    },
];

/// `[project] skate`: the one setting every file must write, so an older
/// Skate refuses the project instead of failing on code it can't read.
pub(crate) const SKATE: Setting = Setting {
    name: "skate",
    kind: Kind::SkateVersion,
    default: None,
    development: None,
    doc: "The oldest Skate version that runs the project, `MAJOR.MINOR`. An\nolder Skate refuses it, and says which version it needs. Before 1.0,\neach minor version may change the language, so a project runs only on\nthe minor version it names. Required: `skate check --write` adds this\nSkate's version to a file without one.",
    details: "It names no patch release, because a project can't depend on anything that a patch release adds. A file without it is refused (E0718). The fix, which `skate check --write` applies, adds the running version.\n\n**Every command stops on it before reading any code** (`check`, `serve`, `test`, `build`, `package`). Without this check, an older Skate would fail somewhere in the middle, on code it can't read. A Skate older than the version named refuses the project, and says which version to install (E0717). There's no override and no download.\n\nA newer Skate runs a project written for an older one within the same major version. This promise starts at 1.0. Before 1.0, the same error's fix moves the project to the running version. `skate check --write` applies it, and then reports any code that has to change. On a line of its own, it says that it moved the project, and tells you to read that version's entry in `CHANGELOG.md`. The error, and `--write`'s line, also say what changed in each version moved past that the move doesn't do for you: **Skate 0.2 made `[files]` strict**, so a 0.1 project that opens files must list them ([`[files]`](files.md); E0719 gives the lines for a database file written in the code).\n\nThere's one `skate` setting per project, never per profile, because the code is the same in every profile. A package names its Skate in the same way, and the lock records it. If this Skate wouldn't run a package as a project, it refuses the package when the program loads. Checking a project's minimum against its dependencies' is **(later)**: before 1.0, they can only name the same minor version anyway. From 1.0, using standard-library API newer than the project's minimum will be an error **(later)**.",
};

/// `[project] buildSize`: the largest program `skate build` writes,
/// which the `.sk8r`'s header records for the readers. Its default is
/// [`crate::DEFAULT_BUILD_SIZE`] written out, and a test holds them
/// equal.
pub(crate) const BUILD_SIZE: Setting = Setting {
    name: "buildSize",
    kind: Kind::Size,
    default: Some("'256MB'"),
    development: None,
    doc: "The largest program that `skate build` writes, measured before the\n`.sk8r` is compressed. Embedded files make up most of a large one. At\nmost `'4GB'`. `skate serve` and `skate run` unpack a `.sk8r` up to the\nsize it was built with.",
    details: "A program larger than this isn't built, and the error gives the size it needs and the line to write. The `.sk8r`'s header records the size, and isn't compressed, so a server knows how much to unpack before it starts. When you run a `.sk8r`, you already trust its code, so trusting the size it was built with adds no risk. [`skate check app.sk8r`](../check.md#built) reads the size in the same way.\n\n**No setting goes past `'4GB'`** (E0703). A server holds the whole program in memory, unpacked, so keep files that large on the disk, and open them through [`[files] read`](files.md#read). If a `.sk8r`'s header claims more, every command refuses the file as damaged.",
};

/// `[network] destinations`: every outbound connection, an HTTP request
/// or a database over the network, goes to one of these, or isn't made.
/// A profile's list adds to the top-level one.
pub(crate) const DESTINATIONS: Setting = Setting {
    name: "destinations",
    kind: Kind::Destinations,
    default: Some("[]"),
    development: None,
    doc: "Where the program may connect, each a scheme, a host, and an optional\nport: `'https://api.stripe.com'`, `'http://localhost:4010'`,\n`'postgres://db.internal'`, `'redis://cache.internal'`. A leading `*.`\nallows every subdomain (`'https://*.amazonaws.com'`), and\n`'https://*'` allows any public HTTPS host (never a private address).\nWith none, the program connects nowhere. A profile's list adds to this\none.",
    details: "This list applies to HTTP and databases alike. It was `[http] destinations`, which is now an error whose fix moves the line. `[http]` keeps [`trustedOrigins`](http.md#trustedOrigins). [*Network*](../permissions.md#network) says what the program sees when a destination isn't listed.",
};

/// `[files] read`: files and folders the program may read while it runs.
pub(crate) const READ: Setting = Setting {
    name: "read",
    kind: Kind::Files,
    default: Some("[]"),
    development: None,
    doc: "Files and folders the program may read: `'templates/'`,\n`'/etc/ssl/certs/internal-ca.pem'`. A database listed here is opened\nfor reading only, and never created. A profile's list adds to this\none.",
    details: "",
};

/// `[files] write`: files and folders the program may read, create,
/// change and delete while it runs.
pub(crate) const WRITE: Setting = Setting {
    name: "write",
    kind: Kind::Files,
    default: Some("[]"),
    development: None,
    doc: "Files and folders the program may read, create, change, and delete:\n`'guestbook.sqlite'`, `'uploads/'`. A database's entry covers SQLite's\nown files beside it (`-journal`, `-wal`, `-shm`). A profile's list\nadds to this one.",
    details: "",
};

/// `[commands] run`: every program `Command.configure` may be given. A
/// profile's list adds to the top-level one, and a script's to both.
pub(crate) const RUN: Setting = Setting {
    name: "run",
    kind: Kind::Commands,
    default: Some("[]"),
    development: None,
    doc: "Programs that this program may run. Each is a bare name (`'git'`),\nwhich the server finds on `PATH` once as it starts and never looks up\nagain, or an absolute path (`'/usr/bin/convert'`). `Command.configure`\nmust be given exactly an entry. No patterns, `~`, or `..`. If a listed\nprogram isn't found, the server refuses to start. A profile's list\nadds to this one.",
    details: "[*Commands*](../permissions.md#commands) says what a listed program may then do, and what this program sees when one isn't listed.",
};

/// `[profiles.<name>.commands] maximum`: how many programs may run at
/// once in one process.
pub(crate) const COMMANDS_MAXIMUM: Setting = Setting {
    name: "maximum",
    kind: Kind::Count,
    default: Some("4"),
    development: None,
    doc: "How many programs may run at once in this process. Starting one more\nis a `StartError` at once, without waiting.",
    details: "",
};

/// `[http] trustedOrigins`: other sites whose pages may send requests
/// that change something (a `Router`'s cross-origin check passes them). A
/// profile's list adds to the top-level one.
pub(crate) const TRUSTED_ORIGINS: Setting = Setting {
    name: "trustedOrigins",
    kind: Kind::Origins,
    default: Some("[]"),
    development: None,
    doc: "Other sites whose pages may send this program requests that change\nsomething (a `POST` from a form there). Write each as the browser\nnames it in `Origin`: `'https://admin.example.com'`,\n`'http://localhost:5173'`. Every other cross-origin request except a\n`GET`, `HEAD`, or `OPTIONS` is refused with 403. A profile's list adds\nto this one.",
    details: "*Origin* is the web's word here. An origin says who may call you, and a [destination](network.md#destinations) says where you may call. A profile's list adds to the top-level one, as its destinations do: `[profiles.development.http] trustedOrigins = ['http://localhost:5173']` lets a development server's pages send such requests too.",
};

/// `[html] resourceOrigins`: other sites a page may load as its own
/// (`ResourceUrl.fromString` accepts an `https` URL on one). A
/// profile's list adds to the top-level one.
pub(crate) const RESOURCE_ORIGINS: Setting = Setting {
    name: "resourceOrigins",
    kind: Kind::Origins,
    default: Some("[]"),
    development: None,
    doc: "Other sites a page may load scripts, stylesheets, frames, and other\nresources from, each an `https` origin: `'https://cdn.example.com'`.\n`ResourceUrl.fromString` accepts an `https` URL on one of them, and a\npath on this site. A template's `<script src>` and the like take only\na `ResourceUrl`. A profile's list adds to this one.",
    details: "Each entry is an exact origin, a host and a port as a browser compares them, with no wildcards. A script from another site runs as if it were this site's own, so you must name each site that a page loads from. Only `https` is accepted, because someone on the way can change a page's resources that load over `http`. A profile's list adds to the top-level one: `[profiles.development.html] resourceOrigins = ['https://localhost:5173']` lets a development server's pages load from a local build server. [`@skate.html`](../../std/html.md#resource-urls) says what a page may load.",
};

/// `[http] hosts`: the names a request may be sent to. A profile's list
/// adds to the top-level one ([`PROFILE_HOSTS`]).
pub(crate) const HOSTS: Setting = Setting {
    name: "hosts",
    kind: Kind::Hosts,
    default: Some("[]"),
    development: None,
    doc: "The host names this program answers to, as a browser sends them in\n`Host`, without the port: `'example.com'`, `'www.example.com'`, or\n`'*.example.com'` for every subdomain. A request for any other host is\nanswered with 421 Misdirected Request. If none is listed, `skate\nserve` refuses to start the `production` profile, or one you declare.\nA profile's list adds to this one.",
    details: "Skate builds `request.url` from the host that a request names, so without this list a client could choose that host. If you mailed a password-reset link made from `request.url`, the link would point wherever the client said. A rebound DNS name could also reach the server as another site.\n\nBehind a [trusted proxy](#trustedProxies), the server checks the host that the proxy forwards (`x-forwarded-host`, or `host=` in `forwarded`), if the proxy sends one, and otherwise `Host`. So either have the proxy forward the client's host, or list the name that the proxy sends.\n\nA name is compared without regard to case. `'*.example.com'` covers `a.example.com` and `a.b.example.com` but not `example.com`, as in [`destinations`](network.md#destinations). The `development` profile lists `'localhost'`, `'127.0.0.1'`, and `'[::1]'` unless it writes its own.\n\n**Refused** (E0703): a scheme, a port, a path, a `*` anywhere but a leading `*.`, and an empty entry.",
};

/// `[profiles.<name>.http] hosts`: [`HOSTS`], with the names a
/// development server is reached by as the `development` profile's.
pub(crate) const PROFILE_HOSTS: Setting = Setting {
    development: Some("['localhost', '127.0.0.1', '[::1]']"),
    ..HOSTS
};

/// `[profiles.<name>.http] trustedProxies`: the peers whose
/// `forwardedHeader` names the client. Per profile only, since the
/// proxies in front of a server differ by deployment.
pub(crate) const TRUSTED_PROXIES: Setting = Setting {
    name: "trustedProxies",
    kind: Kind::Proxies,
    default: Some("[]"),
    development: None,
    doc: "The proxies in front of this server, such as nginx: addresses\n(`'127.0.0.1'`), CIDRs (`'10.0.0.0/8'`), or `'unix'` for whatever\nconnects to the server's own Unix socket. When a request comes from\none of them, the server reads its client from `forwardedHeader`, right\nto left, skipping the proxies, and its scheme is `scheme`. From any\nother peer (a peer is the machine that connected), the server ignores\nthe header, because anyone can write it: the client is the peer, and\nover a Unix socket there is none. Needs `forwardedHeader` and\n`scheme`.",
    details: "With [`forwardedHeader`](#forwardedHeader), this setting says which proxies may name the client, and in which header ([*The client's address*](../../std/http.md#client-address)). `trustedProxies`, `forwardedHeader`, and `scheme` are per profile only, because each deployment has its own proxies in front of the server. Under the top-level `[http]`, each is refused (E0704). A reload applies a change to any of them.\n\nSkate refuses these, and gives the entry to write instead (E0703):\n\n- anything that isn't an address, a CIDR, or `'unix'` (`localhost`, a port, brackets, `10.1.2.3/8` with bits past its length, `::ffff:10.0.0.1`);\n- **`0.0.0.0/0` and `::/0`**, which would let anyone name the client.\n\nIt also refuses `trustedProxies` without `forwardedHeader` and `scheme`, or either of those without `trustedProxies` (E0768), and gives the line to add.",
};

/// `[profiles.<name>.http] forwardedHeader`: the one header the trusted
/// proxies set. No default: the operator says what their proxy sends.
pub(crate) const FORWARDED_HEADER: Setting = Setting {
    name: "forwardedHeader",
    kind: Kind::ForwardedHeader,
    default: None,
    development: None,
    doc: "The header that the `trustedProxies` set to name the client:\n`'x-forwarded-for'` (nginx, HAProxy, most load balancers) or\n`'forwarded'` (RFC 7239's `for=`). The server reads only this one. If\nit trusted both, a client could send the one that the proxy doesn't\noverwrite. Required with `trustedProxies`, and has no default.",
    details: "",
};

/// `[profiles.<name>.http] scheme`: how clients reach the trusted
/// proxies. No default: the operator says what their proxy serves.
pub(crate) const SCHEME: Setting = Setting {
    name: "scheme",
    kind: Kind::Scheme,
    default: None,
    development: None,
    doc: "How clients reach the proxies in `trustedProxies`, `'https'` or\n`'http'`. A request through one of them has this scheme in\n`request.url`. The server reads no header for it, because nothing\nshows who wrote one. Without a trusted proxy, the scheme is the\nconnection's. Required with `trustedProxies`, and has no default.",
    details: "The server never reads `x-forwarded-proto` or `forwarded`'s `proto=`. A proxy passes a client's own `x-forwarded-proto` through unless it's told to replace it. If the proxy sent none, the site would look like `http`, which would break its links and the check of a request's origin. The deployment knows what its clients are told, as it does for [`hosts`](#hosts). You can't describe one proxy that serves both `http` and `https` to one app. Have the proxy redirect `http` to `https` instead.",
};

/// `[http] blockedCidrs`: clients refused before the program sees
/// them. A profile's list adds to the top-level one.
pub(crate) const BLOCKED_CIDRS: Setting = Setting {
    name: "blockedCidrs",
    kind: Kind::Blocked,
    default: Some("[]"),
    development: None,
    doc: "Clients that the server answers with 403 Forbidden before the program\nsees them. Each entry is a CIDR: `'198.51.100.0/24'`,\n`'2001:db8:42::/64'`, or one address as `'203.0.113.7/32'`. The server\nreads each request's client as `request.clientAddress` is read, behind\n`trustedProxies`. A profile's list adds to this one.",
    details: "The server logs the refusal, with the client, like its other refusals before `onRequest` ([*Blocked clients*](../request-lifecycle.md#blocked-clients)). A reload applies a change.\n\nThis list is for the addresses that a person decided to refuse. In a comment beside each one, you can say why and since when. If a block should end by itself, for example after too many failed sign-ins, use a rate limit in the program instead ([`@skate.ratelimit`](../../std/ratelimit.md)).\n\nEach entry is read as [`Cidr.parse`](../../std/network.md#cidrs) reads one. **Refused** (E0703):\n\n- **A bare address**, because an entry is a CIDR. Write one IPv4 address with `/32`, and one IPv6 address with `/128`. For a bare IPv6 address, the fix offers its `/64`, because a client is usually given the whole `/64` and can move to the next address at will.\n- Anything else that isn't a CIDR (with the entry to write instead), or that has bits set past its length.\n- An IPv4-mapped address (`::ffff:192.0.2.1`), which the server reads as IPv4.\n- **`0.0.0.0/0` and `::/0`**, which would refuse everyone.\n- A CIDR that holds a trusted proxy or this machine's loopback address (`127.0.0.1`, `::1`). It would refuse every client behind the proxy, or the proxy itself.",
};

/// A profile's settings outside any section: `[profiles.production]
/// workingDirectory`.
pub(crate) const PROFILE_SETTINGS: &[Setting] = &[WORKING_DIRECTORY];

/// `[profiles.<name>]`: a profile, with its settings outside any
/// section. Its sections are [`PROFILE_SECTIONS`].
pub(crate) const PROFILE: Section = Section {
    name: "profiles",
    doc: "How the program runs differs by deployment, so you set the rest per\nprofile. `skate serve --profile <name>` picks one, and `production` is\nthe default. `development` adds detailed error pages. You may declare\nmore (`[profiles.qa.server]` and so on). A profile you declare must\nset every setting itself, because only these two have defaults.",
    details: "",
    settings: PROFILE_SETTINGS,
};

/// `[profiles.<name>.parameters]`: the app's own values, whose names
/// are the app's, so the schema lists none.
pub(crate) const PARAMETERS: Section = Section {
    name: "parameters",
    doc: "The app's own values for this profile. The app reads them with\n`ProfileParameters.decode(Parameters, ProfileParameters.read())` from\n`@skate.process`. Each profile lists its own, and `skate check` reads\nevery profile's against the type. This file is committed, so put a\nsecret in an environment variable instead.",
    details: "",
    settings: &[],
};

/// `[scripts.<name>]`: a declared script, with its `entrypoint`. Its
/// sections are [`SCRIPT_SECTIONS`].
pub(crate) const SCRIPT: Section = Section {
    name: SCRIPTS,
    doc: "A script that `skate run` knows by name (`skate run prune`), built\ninto the `.sk8r` with the app. Its permissions add to the program's for\nthat script only, from its `main` on: its top level needs none. A\nscript that isn't declared still runs from a checkout, by its path,\nwith the program's grants.",
    details: "",
    settings: &[SCRIPT_ENTRYPOINT],
};

/// Whether a profile you declare must write `setting`, which is in the
/// profile's section `section` (E0705). A list adds to the top-level one,
/// so writing none is the usual case; running in the background is a
/// choice a profile makes by writing `[daemon]`, and so is running
/// programs, by writing `[commands]`; and `workingDirectory` has a
/// default every profile shares.
pub(crate) fn must_declare(section: &str, setting: &Setting) -> bool {
    !matches!(
        setting.kind,
        Kind::Destinations
            | Kind::Origins
            | Kind::Hosts
            | Kind::Files
            | Kind::Proxies
            | Kind::ForwardedHeader
            | Kind::Scheme
            | Kind::Blocked
    ) && section != DAEMON
        && section != "commands"
        && PROFILE_SECTIONS.iter().any(|s| s.name == section)
}

/// `[profiles.<name>] workingDirectory`: where relative paths the program
/// opens while it runs (a SQLite file) start from.
pub(crate) const WORKING_DIRECTORY: Setting = Setting {
    name: "workingDirectory",
    kind: Kind::Directory,
    default: None,
    development: None,
    doc: "The folder where relative paths start when the program opens them\nwhile it runs, such as the file in `'sqlite:guestbook.sqlite'`. It's\nabsolute, or relative to the default. The default is the folder that\nholds this file, or the folder that holds the `.sk8r` when you run one\nthat `skate build` wrote. It's never the directory the server was\nstarted in. `~` isn't expanded, so it's refused. If the folder isn't\nthere, `skate serve` and `skate test` don't start. Paths in\n`embedFile` don't use it: they're read when the program is compiled,\nfrom the folder that holds this file.",
    details: "Relative [`[files]`](files.md) entries start at this folder too. Naming a folder here doesn't let the program open the files in it, and the path you write here needs no entry.",
};

/// The sections of a profile: how one deployment runs.
pub(crate) const PROFILE_SECTIONS: &[Section] = &[
    Section {
        name: "server",
        doc: "How `skate serve` listens and runs requests.",
        details: "",
        settings: &[
            Setting {
                name: "address",
                kind: Kind::Address,
                default: Some("'127.0.0.1:8080'"),
                development: None,
                doc: "Where to listen: a TCP address (`'127.0.0.1:8080'`, `'0.0.0.0:80'`,\n`'[::1]:8080'`), or a Unix socket (`'unix:/run/app.sock'`). Run behind\na reverse proxy that handles TLS.",
                details: "A socket's path needs no [`[files]`](files.md) entry: the setting is the declaration.",
            },
            Setting {
                name: "workers",
                kind: Kind::Workers,
                default: None,
                development: None,
                doc: "How many requests run at once, each on its own worker thread. Write a\nnumber, or `{ minimum = 2, maximum = 16 }` to start with the minimum\nand add workers while requests are waiting. The default is the number\nof CPU cores. Raise it when requests spend most of their time waiting\non a database or another site.",
                details: "**A worker runs one request at a time, and waits with it**: while the request waits on a database, Redis, or another site, its worker does nothing else. The default suits requests that spend their time computing.\n\nWhen requests spend most of their time waiting, as they do with the database on another machine, set about **the cores × (a request's whole time ÷ its time computing)**. For example, on 24 cores, a request of 1ms of Skate and three queries of 1ms each takes 4ms, and computes for 1ms of it. It needs about 24 × 4 ÷ 1 = 96 workers. At the default of 24, all 24 are busy while only a quarter of the cores are. [*Choose how many workers to run*](../../guides/choose-the-workers.md) says how to measure the two times, and how many database connections the workers need.\n\n**What a worker costs:**\n\n- **When it's idle**, a worker costs its thread and its constants. The thread has a stack of 16MB of address space, of which only what it uses takes memory. The worker also has its own copy of each top-level constant it has read, made on the first request there to read it. It holds no request's values between requests.\n\n  [`limits.shared`](limits.md#shared) counts those copies for every worker the server may have (`maximum`, for a range), and counts `bytes` (such as an embedded file's) once for them all. More workers can therefore take a server over that limit. It then refuses to start (E0720), and names the fixes.\n- **When it runs a request**, a worker costs up to [`limits.memory`](limits.md#memory) more, for the request's Skate values. So the workers × `limits.memory` is the most that the requests can hold at once: 96 × 128MB is 12GB, though most requests use far less.\n- **Open files**: 4 for each worker the server may have, for a SQLite file and the files beside it, or for a connection to a database server. The server counts them when it checks, as it starts, how many files it may open (E0735, beside [`connections.maximum`](#connections.maximum)).\n\nWorkers above `minimum` stop after 10 seconds with nothing to do.",
            },
            Setting {
                name: "queue",
                kind: Kind::Table(QUEUE),
                default: Some("{ capacity = 256, wait = '10s' }"),
                development: None,
                doc: "Requests waiting for a worker.",
                details: "",
            },
            Setting {
                name: "connections",
                kind: Kind::Table(CONNECTIONS),
                default: Some("{ maximum = 1024, stall = '30s' }"),
                development: None,
                doc: "The connections clients hold open.",
                details: "A WebSocket or an event stream doesn't count here once the server holds it. Those have their own maximums, [`websockets.maximum`](websockets.md#maximum) and [`eventStreams.maximum`](event-streams.md#maximum). An event stream's connection closes when its stream ends.\n\n`stall` is the only limit on how long the server waits to write. If a client stops reading a response, an event stream, or a WebSocket's messages for that long, the server closes its connection. TCP keepalive is on for every connection, so the server finds one whose client vanished without closing it.",
            },
            Setting {
                name: "shutdownTimeout",
                kind: Kind::Duration,
                default: Some("'30s'"),
                development: None,
                doc: "On shutdown, how long the server lets running and waiting requests\nfinish before it stops anyway.",
                details: "",
            },
        ],
    },
    Section {
        name: "limits",
        doc: "What the program may use. A request over its time or memory is stopped\nwith an error (500), and one with too large a body is refused (413). A\nserver whose constants would take more than `shared` doesn't start.",
        details: "",
        settings: &[
            Setting {
                name: "time",
                kind: Kind::TimeLimit,
                default: Some("'30s'"),
                development: None,
                doc: "Wall-clock time for running the request: one value, or\n`{ default = '30s', maximum = '2m' }` to let a request raise its own\nup to `maximum` with `setLimits`.",
                details: "One value is both the default and the maximum, so no request may raise it, and a `setLimits` that asks for more panics. With a table, each request starts with `default`. [`setLimits`](../../std/process.md#setLimits) may raise it as far as `maximum`, counted from when the request started, and may always lower it. `maximum` must be at least `default` (E0703).\n\nThe server waits `server.queue.wait` + `maximum` + 5 seconds for a request before it gives up on its worker. If you raise `maximum`, a stuck worker takes that much longer to be replaced.",
            },
            Setting {
                name: "memory",
                kind: Kind::MemoryLimit,
                default: Some("'128MB'"),
                development: None,
                doc: "Memory for the request's Skate values (not the whole process's): one\nvalue, or `{ default = '128MB', maximum = '512MB' }` to let a request\nraise its own up to `maximum` with `setLimits`.",
                details: "One value is both the default and the maximum, as for [`time`](#time). A request's [`body`](#body) counts under `default`, because it's charged before any code could raise the limit. At most, every worker may hold a request at `maximum` at once. To plan the machine's memory, allow `server.workers`' most × `maximum`, beside [`shared`](#shared).",
            },
            Setting {
                name: "shared",
                kind: Kind::Size,
                default: Some("'256MB'"),
                development: None,
                doc: "Memory for the top-level constants, which every request shares and\nwhich don't count under `memory`. Each worker keeps its own copy, and\n`bytes` (such as an embedded file's) are kept once for all of them.\nThe server checks this as it starts, and refuses to start if the\nconstants would take more.",
                details: "As the server starts and on each reload, computing the constants may take as much memory as `shared`, or 512MB if that's more. It may take 60 seconds, whatever [`time`](#time) says. If a load goes past either limit, the server doesn't start. If a load needs more memory, raise `shared`.",
            },
            Setting {
                name: "body",
                kind: Kind::Size,
                default: Some("'8MB'"),
                development: None,
                doc: "The largest request body accepted. A larger one is answered with 413\nContent Too Large, before any of it is read when its `Content-Length`\nsays so. A body counts under `memory` too, so this can't be more than\n`memory` (its `default`), or more than `bodies`.",
                details: "",
            },
            Setting {
                name: "bodies",
                kind: Kind::Size,
                default: Some("'256MB'"),
                development: None,
                doc: "Memory for the bodies of every request at once: those arriving, and\nthose waiting or running. If a request's body doesn't fit in what's\nleft, the server answers with 503 Service Unavailable and\n`Retry-After`. At least `body`.",
                details: "The server sets the space aside from a body's `Content-Length` before it reads the body, or as a body without one arrives. It gives the space back when it answers the request. This limits what the server holds when many clients send bodies at once, which `body` alone doesn't: a thousand connections that each send 8MB would be 8GB.",
            },
            Setting {
                name: "minimumUploadPerSecond",
                kind: Kind::Size,
                default: Some("'8KB'"),
                development: None,
                doc: "How fast a request's body must arrive, on average, once it has been\narriving for 30 seconds. The server answers a slower one with 408\nRequest Timeout, and closes its connection.",
                details: "An upload is the request's [`body`](#body), which counts under [`bodies`](#bodies) while it arrives. For the first 30 seconds, any speed is accepted, so at the default a body of up to 240KB is never checked. After that, a body must have arrived at this many bytes for each second since it began. The slowest body accepted takes `body` divided by this, and 30 seconds more: about 17 minutes for an 8MB body at the defaults.\n\nThe limit applies only while a body is arriving. It never applies to a `GET`, or to a response, which [`server.connections.stall`](server.md#connections.stall) covers. The time a body takes to arrive doesn't count under [`time`](#time), which is for running the request.",
            },
        ],
    },
    Section {
        name: WEBSOCKETS,
        doc: "WebSocket connections. The server holds them open on its own threads\nbetween messages, with no worker waiting on them. Read once, as the\nserver starts. At most they take `maximum` × (about 6KB + `state` +\n`buffer`). With these defaults, that's 278MB if every client were\nstalled at both limits, and about 6MB when they're idle.",
        details: "**The server speaks the protocol itself.** It answers pings. It closes with 1002 for a frame that the protocol forbids, and with 1007 for text that isn't UTF-8. It offers no compression (`permessage-deflate`). On shutdown, it sends every connection 1001, and waits for the clients' replies within `shutdownTimeout`.\n\n**Each connection is an open file.** As the server starts, it checks that the process may open enough files for `maximum`, the connections that `server.connections.maximum` allows, the event streams, and the workers' own files. It raises its own limit as far as the system allows, and logs this. If that's still too few, the server refuses to start (E0735). The error names both numbers and the `ulimit -n` or systemd `LimitNOFILE=` line that fixes it. The startup log gives the most memory that the connections could take: `websockets: up to 1024, at most 278MB (6MB when idle)`.\n\nTo accept a connection and handle its messages, read [*WebSockets*](../../std/http/websocket.md#websockets).",
        settings: &[
            Setting {
                name: "maximum",
                kind: Kind::Count,
                default: Some("1024"),
                development: None,
                doc: "How many may be open at once. One more handshake is answered with 503\nService Unavailable. Each connection is an open file, so the server\nchecks as it starts that the process may open enough (`ulimit -n`).",
                details: "",
            },
            Setting {
                name: "message",
                kind: Kind::Size,
                default: Some("'64KB'"),
                development: None,
                doc: "The largest message a client may send, its fragments joined. As soon\nas a fragment takes the message past this size, the server closes the\nconnection with 1009 (message too big), so it never holds the whole\nmessage.",
                details: "",
            },
            Setting {
                name: "state",
                kind: Kind::Size,
                default: Some("'16KB'"),
                development: None,
                doc: "The largest state a connection's handler may keep between messages.\nOver it, the server closes the connection with 1011 (internal error).",
                details: "",
            },
            Setting {
                name: "buffer",
                kind: Kind::Size,
                default: Some("'256KB'"),
                development: None,
                doc: "How much may wait to be sent to one client that reads slowly. Past it,\nthe server closes the connection with 1013 (try again later), and\ndoesn't drop messages. A client that reconnects reads the current\nstate, but one that missed some messages without knowing would be\nwrong.",
                details: "",
            },
            Setting {
                name: "ping",
                kind: Kind::Duration,
                default: Some("'30s'"),
                development: None,
                doc: "How long a connection may be silent before the server pings it. If\nnothing comes from the client for as long again, the server takes the\nclient to be gone and closes the connection.",
                details: "",
            },
        ],
    },
    Section {
        name: EVENT_STREAMS,
        doc: "Event streams (server-sent events, which a browser's `EventSource`\nreads). The server holds them open on its own threads, with no worker\nwaiting on them, as it holds WebSockets. `websockets.state` limits a\nstream's state. Read once, as the server starts. At most they take\n`maximum` × (about 6KB + `websockets.state` + `buffer`).",
        details: "",
        settings: &[
            Setting {
                name: "maximum",
                kind: Kind::Count,
                default: Some("1024"),
                development: None,
                doc: "How many may be open at once. One more is answered with 503 Service\nUnavailable. Each is an open file. As the server starts, it counts\nthem with `websockets.maximum` when it checks that the process may\nopen enough (`ulimit -n`).",
                details: "",
            },
            Setting {
                name: "buffer",
                kind: Kind::Size,
                default: Some("'256KB'"),
                development: None,
                doc: "How much may wait to be sent to one client that reads slowly. Past it,\nthe server ends the stream, and doesn't drop messages. The browser\nreconnects by itself and reads the current state.",
                details: "",
            },
            Setting {
                name: "ping",
                kind: Kind::Duration,
                default: Some("'30s'"),
                development: None,
                doc: "How long a stream may go with nothing sent before the server sends a\ncomment line, which the browser ignores. This stops a proxy from\nclosing the stream as idle, and finds a client that has gone.",
                details: "",
            },
        ],
    },
    Section {
        name: "log",
        doc: "The log: one entry per line on standard error.",
        details: "",
        settings: &[
            Setting {
                name: "minimumLevel",
                kind: Kind::Level,
                default: Some("'info'"),
                development: Some("'debug'"),
                doc: "The lowest level of entry that the log keeps: `'debug'`, `'info'`,\n`'warning'`, or `'error'`. The development profile keeps everything.",
                details: "",
            },
            Setting {
                name: "requests",
                kind: Kind::Boolean,
                default: Some("false"),
                development: Some("true"),
                doc: "Whether every request gets an entry when it's answered (`GET /entries\n200 3ms`), and every WebSocket gets one as it opens and one as it\nends. A request answered with 500 or above always gets one. Off in\nproduction, where a reverse proxy usually keeps the access log.",
                details: "",
            },
        ],
    },
    Section {
        name: "timers",
        doc: "The timers the program sets with `Timers` from `@skate.process`, which\nthe process keeps in memory until each one runs.",
        details: "",
        settings: &[Setting {
            name: "maximum",
            kind: Kind::Count,
            default: Some("100000"),
            development: None,
            doc: "How many timers may wait at once, across every `Timers` value. Setting\none more panics in the code that sets it. Each timer costs its key and\nits context, a few hundred bytes. Read as the server starts.",
            details: "",
        }],
    },
    Section {
        name: "subscriptions",
        doc: "The channels the program subscribes to with `@skate.channel`. The\nserver holds one connection per Redis server for them, and always\nreads it. Each message waits its turn in its channel's buffer. Read\nonce, as the server starts. At most they hold `maximum` × `buffer`, if\nevery channel were stalled at once.",
        details: "",
        settings: &[
            Setting {
                name: "maximum",
                kind: Kind::Count,
                default: Some("10000"),
                development: None,
                doc: "How many channels may be subscribed at once in a process. One more\npanics in the code that subscribes. So a loop that subscribes per user\nand never unsubscribes gives an error, and doesn't grow without limit.",
                details: "",
            },
            Setting {
                name: "message",
                kind: Kind::Size,
                default: Some("'64KB'"),
                development: None,
                doc: "The largest message delivered. A larger one isn't delivered, and\ncounts as lost: the channel's `onMissed` runs. Don't raise this for\nlarge messages. Publish an id, and let the handler read the rest.",
                details: "",
            },
            Setting {
                name: "buffer",
                kind: Kind::Size,
                default: Some("'1MB'"),
                development: None,
                doc: "How much may wait for its turn on one channel while its handler runs\nfor the messages before. Past it, the server drops what's waiting, and\nthe channel's `onMissed` runs next. The server does this so that it\nnever leaves its connection unread.",
                details: "",
            },
        ],
    },
    Section {
        name: DAEMON,
        doc: "Running in the background, with `skate serve -d`. Optional, in a profile\nyou declare too: without `pidFile` and `logFile`, `-d` is refused.\nRelative paths start at the profile's `workingDirectory`.",
        details: "[`skate serve -d`](../serve.md) runs the server in the background with these files. A path written here needs no [`[files]`](files.md) entry: the setting is the declaration.",
        settings: &[
            Setting {
                name: "pidFile",
                kind: Kind::File("/run/app/app.pid"),
                default: None,
                development: None,
                doc: "The file that holds the server's process id while it runs. The server\nwrites it whenever this is set, in the foreground too, and removes it\nwhen it stops. The server keeps the file locked, so a second server\nwith the same file refuses to start. `skate serve stop` and `skate\nserve status` find the server through it.",
                details: "",
            },
            Setting {
                name: "logFile",
                kind: Kind::File("/var/log/app/app.log"),
                default: None,
                development: None,
                doc: "Where a server started with `-d` writes its log, and anything else on\nits standard output and error, adding to the end. Only the file's\nowner and group can read it. After log rotation has moved the file\naway, SIGUSR1 makes the server open it again. In the foreground, the\nlog stays on standard error.",
                details: "",
            },
            Setting {
                name: "rotateLog",
                kind: Kind::Rotation,
                default: None,
                development: None,
                doc: "How often a server started with `-d` starts a new `logFile`: `'1h'`,\n`'2h'`, `'3h'`, `'4h'`, `'6h'`, `'8h'`, or `'12h'`, or a whole number\nof days (`'1d'`, `'7d'`). Boundaries are in UTC, counted from\nmidnight: `'6h'` rotates at 00:00, 06:00, 12:00, and 18:00, `'1d'` at\n00:00, and `'7d'` every seven days counted from 1 January 1970. The\nserver renames the old file for the period it holds,\n`app.log.2026-11-16` (hourly, `app.log.2026-11-16T09`), then\ncompresses it to `app.log.2026-11-16.gz`. Needs `keepLogs`. Use this\nor logrotate, not both. If this isn't set, the server never rotates\nits log.",
                details: "",
            },
            Setting {
                name: "keepLogs",
                kind: Kind::Count,
                default: None,
                development: None,
                doc: "How many compressed logs `rotateLog` keeps beside `logFile`. The\nserver deletes older ones after each rotation, and as it starts.\nRequired with `rotateLog`.",
                details: "",
            },
        ],
    },
    Section {
        name: "network",
        doc: "Where this profile may also connect, such as a local mock in\ndevelopment. Added to the top-level `[network] destinations`.",
        details: "",
        settings: &[DESTINATIONS],
    },
    Section {
        name: "files",
        doc: "Files this profile may also open, such as a development scratch\nfolder. Added to the top-level `[files] read` and `write`.",
        details: "",
        settings: &[READ, WRITE],
    },
    Section {
        name: "http",
        doc: "The host names this profile also answers to, the origins it also\ntrusts, and the proxies in front of it. The names and origins are\nadded to the top-level `[http] hosts` and `trustedOrigins`.",
        details: "",
        settings: &[
            PROFILE_HOSTS,
            TRUSTED_ORIGINS,
            BLOCKED_CIDRS,
            TRUSTED_PROXIES,
            FORWARDED_HEADER,
            SCHEME,
        ],
    },
    Section {
        name: "html",
        doc: "Which origins this profile's pages may also load from, added to the\ntop-level `[html] resourceOrigins`.",
        details: "",
        settings: &[RESOURCE_ORIGINS],
    },
    Section {
        name: "commands",
        doc: "The programs this profile may also run, added to the top-level\n`[commands] run`, and how many may run at once.",
        details: "",
        settings: &[RUN, COMMANDS_MAXIMUM],
    },
];

/// The annotated `skate.toml`: every setting with what it does and, as
/// a comment, its default.
pub(crate) fn example() -> String {
    let mut out = String::from(
        "# skate.toml: a Skate project's settings.\n#\n# Every setting but `[project] skate` is optional. The values below,\n# commented out, are the defaults; uncomment a line to change it.\n",
    );
    for section in SECTIONS {
        out.push('\n');
        comment(&mut out, section.doc);
        out.push_str(&format!("[{}]\n", section.name));
        settings(&mut out, section.settings, false);
    }
    out.push('\n');
    comment(&mut out, PROFILE.doc);
    out.push('\n');
    out.push_str(&format!("[profiles.{PRODUCTION}]\n"));
    settings(&mut out, PROFILE.settings, false);
    for section in PROFILE_SECTIONS {
        out.push('\n');
        comment(&mut out, section.doc);
        out.push_str(&format!("[profiles.{PRODUCTION}.{}]\n", section.name));
        settings(&mut out, section.settings, false);
    }
    out.push('\n');
    comment(&mut out, PARAMETERS.doc);
    out.push_str(&format!(
        "[profiles.{PRODUCTION}.parameters]\n# payments = 'live'\n"
    ));
    out.push('\n');
    comment(&mut out, SCRIPT.doc);
    out.push_str(&format!("# [{SCRIPTS}.prune]\n"));
    comment(&mut out, SCRIPT_ENTRYPOINT.doc);
    out.push_str("# entrypoint = 'scripts/prune.sk8'\n");
    for section in SCRIPT_SECTIONS {
        out.push('\n');
        comment(&mut out, section.doc);
        out.push_str(&format!("# [{SCRIPTS}.prune.{}]\n", section.name));
        let example = match section.name {
            "files" => "# write = ['exports/']",
            "network" => "# destinations = ['https://api.example.com']",
            "commands" => "# run = ['pg_dump']",
            _ => "# logFile = 'prune.log'\n# pidFile = 'prune.pid'",
        };
        out.push_str(&format!("{example}\n"));
    }
    out.push('\n');
    comment(
        &mut out,
        "The development profile has the same defaults, but for these:",
    );
    for section in PROFILE_SECTIONS {
        if section.settings.iter().all(|s| s.development.is_none()) {
            continue;
        }
        out.push('\n');
        out.push_str(&format!("[profiles.{DEVELOPMENT}.{}]\n", section.name));
        settings(&mut out, section.settings, true);
    }
    out
}

/// The settings of a section, each with its doc and its default commented
/// out; with `development`, only those whose development default differs.
fn settings(out: &mut String, settings: &[Setting], development: bool) {
    for setting in settings {
        let default = match (development, setting.development) {
            (true, None) => continue,
            (true, Some(default)) => Some(default),
            (false, _) => setting.default,
        };
        if !development {
            out.push('\n');
            comment(out, setting.doc);
            if let Kind::Table(inner) = setting.kind {
                for item in inner {
                    for (i, line) in item.doc.lines().enumerate() {
                        if i == 0 {
                            out.push_str(&format!("#   {}: {line}\n", item.name));
                        } else {
                            out.push_str(&format!("#     {line}\n"));
                        }
                    }
                }
            }
        }
        match (setting.kind, default) {
            // Required, so written out rather than commented.
            (Kind::SkateVersion, _) => {
                out.push_str(&format!(
                    "{} = '{}'\n",
                    setting.name,
                    crate::read_current_minor()
                ));
            }
            (_, Some(default)) => out.push_str(&format!("# {} = {default}\n", setting.name)),
            // No default to show: an example instead.
            (kind, None) => out.push_str(&format!("# {} = {}\n", setting.name, kind.example())),
        }
    }
}

fn comment(out: &mut String, text: &str) {
    for line in text.lines() {
        out.push_str("# ");
        out.push_str(line);
        out.push('\n');
    }
}
