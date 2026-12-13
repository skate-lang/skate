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
    /// The proxies trusted to say who the client is: addresses, ranges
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
                "Text: a TCP address, `'127.0.0.1:8080'`, `'0.0.0.0:80'` or `'[::1]:8080'`, or a Unix socket, `'unix:/run/app.sock'`."
            }
            Kind::Count => "A whole number, at least 1: `256`.",
            Kind::Workers => {
                "A whole number, at least 1, or a table, `{ minimum = 2, maximum = 16 }`."
            }
            Kind::Duration => {
                "Text: a length of time with its unit, more than zero, in the two forms a `Duration` is read in ([*A span as text*](../../std/timestamp.md#duration-text)): `'30s'`, `'500ms'`, `'2m'`, `'1h30m'`, `'14d'` or `'PT1H'`."
            }
            Kind::Size => {
                "Text: a whole number with its unit, `B`, `KB`, `MB` or `GB`, each 1024 of the one before: `'100B'`, `'512KB'`, `'128MB'`, `'1GB'`."
            }
            Kind::TimeLimit => {
                "Text: a length of time with its unit, more than zero, as for any duration ([*A span as text*](../../std/timestamp.md#duration-text)): `'30s'`. Or a table of two, `{ default = '30s', maximum = '2m' }`."
            }
            Kind::MemoryLimit => {
                "Text: a whole number with its unit, `B`, `KB`, `MB` or `GB`, each 1024 of the one before: `'128MB'`. Or a table of two, `{ default = '128MB', maximum = '512MB' }`."
            }
            Kind::Level => "Text: `'debug'`, `'info'`, `'warning'` or `'error'`.",
            Kind::Boolean => "`true` or `false`.",
            Kind::Destinations => {
                "A list of text, each a scheme, a host and an optional port: `['https://api.stripe.com', 'postgres://db.internal:5433']`."
            }
            Kind::Origins => {
                "A list of text, each a scheme, a host and an optional port as a browser writes it in `Origin`, with no wildcards and no path: `['https://admin.example.com']`."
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
                "Text: hours that divide a day, `'1h'`, `'2h'`, `'3h'`, `'4h'`, `'6h'`, `'8h'` or `'12h'`, or a whole number of days, `'1d'` or `'7d'`."
            }
            Kind::Proxies => {
                "A list of text, each an address (`'127.0.0.1'`), a range (`'10.0.0.0/8'`, `'fd00::/8'`) or `'unix'`."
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
        doc: "How long a request may wait for a worker. One that waited\nlonger is answered with 503 without running. A timer that falls due\nand a channel's delivery to a subscriber wait in the same queue for\nas long as it takes: neither is refused, since each has to run.",
        details: "",
    },
];

const CONNECTIONS: &[Setting] = &[
    Setting {
        name: "maximum",
        kind: Kind::Count,
        default: Some("1024"),
        development: None,
        doc: "How many connections may be open at once, idle ones and those with a\nrequest waiting or running among them. At the maximum the server\naccepts no more until one closes, and the system holds the rest\nunanswered. Each is an open file, so the server checks as it starts\nthat the process may open enough (`ulimit -n`).",
        details: "",
    },
    Setting {
        name: "stall",
        kind: Kind::Duration,
        default: Some("'30s'"),
        development: None,
        doc: "How long the server waits for a client to read what it's sending.\nA connection whose client has read nothing of it for this long is\nclosed.",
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

/// What a declared script may do beyond the program's own grants, for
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
        doc: "Where `skate run -d` keeps this script's files, relative to the\nprofile's `workingDirectory`. Without them, `-d` takes `--log` and\n`--pid-file`; with them, those flags are refused.",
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
                doc: "The file holding the script's process id while it runs, locked, so\na second launch is refused while the first runs.",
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
        doc: "The files the program may open while it runs, for every profile. With\nnone, it opens no file at all. An entry ending in `/` is a folder and\neverything in it; any other is one file. Relative entries start at\nthe profile's `workingDirectory`.",
        details: "An entry is one file (`'guestbook.sqlite'`), or a folder ending in `/` (`'uploads/'`) that covers everything in it by whole names: `'uploads/'` never covers `uploads2/`. **A folder entry doesn't reach a name in it starting with `.`** (`.env`, `.git/`, `.htpasswd`), at any depth, for reading, writing, inspecting or listing (`File.list` leaves such names out), since those are often deployed by accident beside what a folder should serve: an entry that names one reaches it, `'public/.well-known/'` for what's in that folder or `'public/.env'` for one file, and the refusal names that line. Relative entries start at the profile's [`workingDirectory`](profiles.md#workingDirectory), which isn't granted by being it, and under `skate test` at the running test's own folder ([`skate test`](../test.md)). A profile adds its own under `[profiles.<name>.files]`, and never removes any.\n\n**Refused** (E0703): an empty entry, `~`, `..`, `./` at the start, `\\`, a `*` or `?` (a folder covers what a pattern would; a narrower `*` is possible later), `/proc`, `/sys` and `/dev`, the same entry twice, and **`'/'` and `'./'`**, the whole disk and the whole working directory, which would make the list say nothing.\n\nA path written in `skate.toml` as a setting (the server's socket, `workingDirectory`, the [`[daemon]`](daemon.md) files) needs no entry: the setting is the declaration. The folder an entry names is the deployment's: a program may make it when its own folder is there, but never remove it.\n\n**`skate check` reads the paths written in the code** against every profile's list (E0719): a database file, and a path written in a `FileReader.open`, `File.read`, `FileWriter.open`, `File.write`, `File.remove`, `File.list`, `File.inspect`, `File.createFolder`, `File.createTemporaryFolder`, `File.move` or `File.copy` ([*Files*](../../std/io.md#files)). Reading needs `read` or `write`, writing and removing need `write`, listing a folder needs a folder entry that is it or holds it, inspecting a path needs its file's entry or such a folder entry, and making a folder, or a temporary one in it, needs such a folder entry under `write`; both paths of a move need `write`, and a copy needs `read` or `write` on its `from` and `write` on its `to`. Its fix adds the line, but needs review, so `skate check --write` never grants a file. What the program sees when a path isn't listed is on [*Files*](../grants.md#files). Every path a native opens goes through one gate in the runtime, and the standard library can't build with a way round it.",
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
        doc: "Which other sites a page may load scripts, stylesheets and frames\nfrom, for every profile.",
        details: "",
        settings: &[RESOURCE_ORIGINS],
    },
    Section {
        name: "commands",
        doc: "The programs the program may run with `Command`, for every profile.\nWith none, it runs no program at all. A program, once started, is\noutside every check Skate makes: it reads any file its user can and\nconnects anywhere. This list says which programs, not what they do.",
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
    doc: "The oldest Skate version that runs the project, `MAJOR.MINOR`. An\nolder Skate refuses it, saying which version it needs. Before 1.0,\neach minor version may change the language, so a project runs only\non the minor version it names. Required: `skate check --write` adds\nthis Skate's version to a file without one.",
    details: "It names no patch release, which adds nothing a project can depend on. A file without it is refused (E0718), and the fix, which `skate check --write` applies, adds the running version. **Every command stops on it before reading any code** (`check`, `serve`, `test`, `build`, `package`), since an older Skate would otherwise fail somewhere in the middle on code it can't read: a Skate older than the version named refuses the project, saying which version to install (E0717), with no override and no download.\n\nA newer Skate runs a project written for an older one within the same major version, a promise that starts at 1.0. Before 1.0 the same error's fix moves the project to the running version (`skate check --write`, which says on a line of its own that it moved the project and to read that version's entry in `CHANGELOG.md`, then reports any code that has to change). The error, and `--write`'s line, also say what each version moved past changed that the move doesn't do by hand: **Skate 0.2 made `[files]` strict**, so a 0.1 project that opens files lists them ([`[files]`](files.md); E0719 gives the lines for a database file written in the code).\n\nThere's one per project, never per profile: the code is the same in every one. A package names its Skate the same way, and the lock records it; a package this Skate wouldn't run as a project is refused when the program loads. Checking a project's minimum against its dependencies' is **(later)**: before 1.0 they can only name the same minor version anyway. From 1.0, using standard-library API newer than the project's minimum will be an error **(later)**.",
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
    doc: "The largest program `skate build` writes, measured before the `.sk8r`\nis compressed; embedded files make up most of a large one. At most\n`'4GB'`. `skate serve` and `skate run` unpack a `.sk8r` up to the size\nit was built with.",
    details: "A program larger than this isn't built, and the refusal gives the size it needs and the line to write. The size is recorded in the `.sk8r`'s header, which isn't compressed, so a server knows how much to unpack before it starts; running a `.sk8r` already trusts its code, so trusting the size it was built with adds no risk. [`skate check app.sk8r`](../check.md#built) reads it the same way.\n\n**No setting goes past `'4GB'`** (E0703): a server holds the whole program in memory, unpacked, so files that large belong on the disk, opened through [`[files] read`](files.md#read). A `.sk8r` whose header claims more is refused by every command, as damaged.",
};

/// `[network] destinations`: every outbound connection, an HTTP request
/// or a database over the network, goes to one of these, or isn't made.
/// A profile's list adds to the top-level one.
pub(crate) const DESTINATIONS: Setting = Setting {
    name: "destinations",
    kind: Kind::Destinations,
    default: Some("[]"),
    development: None,
    doc: "Where the program may connect, each a scheme, host and optional port:\n`'https://api.stripe.com'`, `'http://localhost:4010'`,\n`'postgres://db.internal'`, `'redis://cache.internal'`. A leading `*.`\nallows every subdomain (`'https://*.amazonaws.com'`), and `'https://*'`\nany public HTTPS host (never a private address). With none, the\nprogram connects nowhere. A profile's list adds to this one.",
    details: "HTTP and databases alike go through it. It was `[http] destinations`, which is now an error whose fix moves the line; `[http]` keeps [`trustedOrigins`](http.md#trustedOrigins). What the program sees when a destination isn't listed is on [*Network*](../grants.md#network).",
};

/// `[files] read`: files and folders the program may read while it runs.
pub(crate) const READ: Setting = Setting {
    name: "read",
    kind: Kind::Files,
    default: Some("[]"),
    development: None,
    doc: "Files and folders the program may read: `'templates/'`,\n`'/etc/ssl/certs/internal-ca.pem'`. A database listed here is opened\nfor reading only, and never created. A profile's list adds to this one.",
    details: "",
};

/// `[files] write`: files and folders the program may read, create,
/// change and delete while it runs.
pub(crate) const WRITE: Setting = Setting {
    name: "write",
    kind: Kind::Files,
    default: Some("[]"),
    development: None,
    doc: "Files and folders the program may read, create, change and delete:\n`'guestbook.sqlite'`, `'uploads/'`. A database's entry covers SQLite's\nown files beside it (`-journal`, `-wal`, `-shm`). A profile's list adds\nto this one.",
    details: "",
};

/// `[commands] run`: every program `Command.configure` may be given. A
/// profile's list adds to the top-level one, and a script's to both.
pub(crate) const RUN: Setting = Setting {
    name: "run",
    kind: Kind::Commands,
    default: Some("[]"),
    development: None,
    doc: "Programs the program may run, each a bare name (`'git'`), found on\n`PATH` once as the server starts and never looked up again, or an\nabsolute path (`'/usr/bin/convert'`). `Command.configure` must be given\nexactly an entry. No patterns, `~` or `..`. A listed program that\nisn't found refuses the start. A profile's list adds to this one.",
    details: "What a listed program may then do, and what the program sees when one isn't listed, is on [*Commands*](../grants.md#commands).",
};

/// `[profiles.<name>.commands] maximum`: how many programs may run at
/// once in one process.
pub(crate) const COMMANDS_MAXIMUM: Setting = Setting {
    name: "maximum",
    kind: Kind::Count,
    default: Some("4"),
    development: None,
    doc: "How many programs may run at once in this process. One more is a\n`StartError` at once, without waiting.",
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
    doc: "Other sites whose pages may send this program requests that change\nsomething (a `POST` from a form there), each as the browser names it in\n`Origin`: `'https://admin.example.com'`, `'http://localhost:5173'`.\nEvery other cross-origin request but a `GET`, `HEAD` or `OPTIONS` is\nrefused with 403. A profile's list adds to this one.",
    details: "*Origin* is the web's word here: who may call you, where a [destination](network.md#destinations) is where you may call. A profile's list adds to the top-level one, as its destinations do: `[profiles.development.http] trustedOrigins = ['http://localhost:5173']` lets a development server's pages send them too.",
};

/// `[html] resourceOrigins`: other sites a page may load as its own
/// (`ResourceUrl.fromString` accepts an `https` URL on one). A
/// profile's list adds to the top-level one.
pub(crate) const RESOURCE_ORIGINS: Setting = Setting {
    name: "resourceOrigins",
    kind: Kind::Origins,
    default: Some("[]"),
    development: None,
    doc: "Other sites a page may load scripts, stylesheets, frames and other\nresources from, each an `https` origin: `'https://cdn.example.com'`.\n`ResourceUrl.fromString` accepts an `https` URL on one, and a path on\nthis site; a template's `<script src>` and the like take only a\n`ResourceUrl`. A profile's list adds to this one.",
    details: "Each is an exact origin, a host and a port as a browser compares them, with no wildcards: a script from a site runs as this one, so each site a page loads from is named. Only `https` is accepted, since a page loading over `http` can be changed on the way. A profile's list adds to the top-level one: `[profiles.development.html] resourceOrigins = ['https://localhost:5173']` lets a development server's pages load from a local build server. What a page may load is on [`@skate.html`](../../std/html.md#resource-urls).",
};

/// `[http] hosts`: the names a request may be sent to. A profile's list
/// adds to the top-level one ([`PROFILE_HOSTS`]).
pub(crate) const HOSTS: Setting = Setting {
    name: "hosts",
    kind: Kind::Hosts,
    default: Some("[]"),
    development: None,
    doc: "The host names this program answers to, as a browser sends them in\n`Host`, without the port: `'example.com'`, `'www.example.com'`, or\n`'*.example.com'` for every subdomain. A request for any other host is\nanswered with 421 Misdirected Request. `skate serve` refuses to start\nthe `production` profile, or one you declare, with none listed. A\nprofile's list adds to this one.",
    details: "`request.url` is built from the host a request names, so without this list a client could choose it: a password-reset link mailed from `request.url` would point wherever the client said (and a rebound DNS name could reach the server as another site). Behind a [trusted proxy](#trustedProxies), the host checked is the one the proxy forwards (`x-forwarded-host`, or `host=` in `forwarded`), if it sends one, and otherwise `Host`, so either have the proxy forward the client's or list the name it sends. A name is compared without regard to case; `'*.example.com'` covers `a.example.com` and `a.b.example.com` but not `example.com`, as in [`destinations`](network.md#destinations). The `development` profile lists `'localhost'`, `'127.0.0.1'` and `'[::1]'` unless it writes its own.\n\n**Refused** (E0703): a scheme, a port, a path, a `*` anywhere but a leading `*.`, and an empty entry.",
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
    doc: "The proxies in front of this server, such as nginx: addresses\n(`'127.0.0.1'`), ranges (`'10.0.0.0/8'`), or `'unix'` for whatever\nconnects to the server's own Unix socket. A request from one of them\nhas its client read from `forwardedHeader`, right to left, skipping the\nproxies, and its scheme is `scheme`. From any other peer the header is\nignored, since anyone can write it: the client is the peer, and none\nover a Unix socket. Needs `forwardedHeader` and `scheme`.",
    details: "With [`forwardedHeader`](#forwardedHeader), it says which proxies may name the client, and in which header ([*The client's address*](../../std/http.md#client-address)). All three are per profile only, because the proxies in front of a server are a deployment's: written under the top-level `[http]`, each is refused (E0704). A reload applies a change to any of them.\n\n`skate.toml` refuses, with the entry to write instead, anything that isn't an address, a range or `'unix'` (`localhost`, a port, brackets, `10.1.2.3/8` with bits past its length, `::ffff:10.0.0.1`), and **`0.0.0.0/0` and `::/0`**, which would let anyone name the client (E0703); and `trustedProxies` without `forwardedHeader` and `scheme`, or either of those without it (E0768), with the line to add.",
};

/// `[profiles.<name>.http] forwardedHeader`: the one header the trusted
/// proxies set. No default: the operator says what their proxy sends.
pub(crate) const FORWARDED_HEADER: Setting = Setting {
    name: "forwardedHeader",
    kind: Kind::ForwardedHeader,
    default: None,
    development: None,
    doc: "The header `trustedProxies` set to name the client: `'x-forwarded-for'`\n(nginx, HAProxy, most load balancers) or `'forwarded'` (RFC 7239's\n`for=`). Only this one is read, since trusting both would let a client\nsend the one the proxy doesn't overwrite. Required with\n`trustedProxies`, and has no default.",
    details: "",
};

/// `[profiles.<name>.http] scheme`: how clients reach the trusted
/// proxies. No default: the operator says what their proxy serves.
pub(crate) const SCHEME: Setting = Setting {
    name: "scheme",
    kind: Kind::Scheme,
    default: None,
    development: None,
    doc: "How clients reach the proxies in `trustedProxies`, `'https'` or\n`'http'`: a request through one of them has this scheme in\n`request.url`. No header is read for it, since nothing shows who\nwrote one. Without a trusted proxy, the scheme is the connection's.\nRequired with `trustedProxies`, and has no default.",
    details: "`x-forwarded-proto` and `forwarded`'s `proto=` are never read: a proxy passes a client's own `x-forwarded-proto` through unless it's told to replace it, and a site whose proxy sent none would look like `http`, breaking its links and the check of a request's origin. The deployment knows what its clients are told, as it does for [`hosts`](#hosts). One proxy serving both `http` and `https` to one app can't be described: have the proxy redirect `http` to `https` instead.",
};

/// `[http] blockedCidrs`: clients refused before the program sees
/// them. A profile's list adds to the top-level one.
pub(crate) const BLOCKED_CIDRS: Setting = Setting {
    name: "blockedCidrs",
    kind: Kind::Blocked,
    default: Some("[]"),
    development: None,
    doc: "Clients answered 403 Forbidden before the program sees them, each\nentry a CIDR: `'198.51.100.0/24'`, `'2001:db8:42::/64'`, or one\naddress as `'203.0.113.7/32'`. Each request's client is read as\n`request.clientAddress` is, behind `trustedProxies`. A profile's list\nadds to this one.",
    details: "The refusal is logged, with the client, as the server's other refusals before `onRequest` are ([*Blocked clients*](../request-lifecycle.md#blocked-clients)). A reload applies a change. For blocking that ends by itself, after too many failed sign-ins say, use a rate limit in the program instead ([`@skate.ratelimit`](../../std/ratelimit.md)): this list is for the addresses a person decided to refuse, and a comment beside each can say why and since when.\n\nEach entry is read as [`Cidr.parse`](../../std/network.md#ip-ranges) reads one. **Refused** (E0703): **a bare address**, since an entry is a CIDR: one IPv4 address is written with `/32`; for a bare IPv6 address the fix offers its `/64`, since a client is usually given the whole `/64` and can move to the next address at will, and one address is written with `/128`. Also refused: anything that isn't a CIDR (with the entry to write instead), bits set past its length, an IPv4-mapped address (`::ffff:192.0.2.1`, which the server reads as IPv4), **`0.0.0.0/0` and `::/0`**, which would refuse everyone, and a range that holds a trusted proxy or this machine's loopback address (`127.0.0.1`, `::1`), which would refuse every client behind the proxy, or the proxy itself.",
};

/// A profile's settings outside any section: `[profiles.production]
/// workingDirectory`.
pub(crate) const PROFILE_SETTINGS: &[Setting] = &[WORKING_DIRECTORY];

/// `[profiles.<name>]`: a profile, with its settings outside any
/// section. Its sections are [`PROFILE_SECTIONS`].
pub(crate) const PROFILE: Section = Section {
    name: "profiles",
    doc: "How the program runs differs by deployment, so the rest is set per\nprofile. `skate serve --profile <name>` picks one, and `production` is\nthe default; `development` adds detailed error pages. You may declare\nmore (`[profiles.qa.server]` and so on), and a profile you declare must\nset every setting itself: only these two have defaults.",
    details: "",
    settings: PROFILE_SETTINGS,
};

/// `[profiles.<name>.parameters]`: the app's own values, whose names
/// are the app's, so the schema lists none.
pub(crate) const PARAMETERS: Section = Section {
    name: "parameters",
    doc: "The app's own values for this profile, which it reads with\n`ProfileParameters.decode(Parameters, ProfileParameters.read())` from\n`@skate.process`. Each profile lists its own, and `skate check` reads\nevery profile's against the type. This file is committed, so a\nsecret goes in an environment variable instead.",
    details: "",
    settings: &[],
};

/// `[scripts.<name>]`: a declared script, with its `entrypoint`. Its
/// sections are [`SCRIPT_SECTIONS`].
pub(crate) const SCRIPT: Section = Section {
    name: SCRIPTS,
    doc: "A script `skate run` knows by name (`skate run prune`), built into the\n`.sk8r` with the app. Its grants add to the program's for that script\nonly, from its `main` on: its top level needs none. A script that\nisn't declared still runs from a checkout, by its path, with the\nprogram's grants.",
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
    doc: "The folder that relative paths the program opens while it runs start\nfrom, such as the file in `'sqlite:guestbook.sqlite'`: absolute, or\nrelative to the default. The default is the folder holding this file,\nor the folder holding the `.sk8r` when running one that `skate build`\nwrote; never the directory the server was started in. `~` isn't\nexpanded, so it's refused. A folder that isn't there stops\n`skate serve` and `skate test` from starting. Paths in `embedFile`\ndon't use it: they're read when the program is compiled, from the\nfolder holding this file.",
    details: "Relative [`[files]`](files.md) entries start at it too, but it isn't granted by being it, and a path written here needs no entry.",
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
                doc: "How many requests run at once, each on its own worker thread: a number,\nor `{ minimum = 2, maximum = 16 }` to start with the minimum and add\nworkers while requests are waiting. The default is the number of CPU\ncores. Raise it when requests spend most of their time waiting on a\ndatabase or another site.",
                details: "**A worker runs one request at a time, and waits with it**: while the request waits on a database, Redis or another site, its worker does nothing else. The default suits requests that spend their time computing. When they spend most of it waiting, as they do with the database on another machine, set about **the cores × (a request's whole time ÷ its time computing)**: on 24 cores, a request of 1ms of Skate and three queries of 1ms each takes 4ms, 1ms of it computing, so it wants about 24 × 4 ÷ 1 = 96 workers. At the default of 24, all 24 are busy while only a quarter of the cores are. [*Choose how many workers to run*](../../guides/choose-the-workers.md) says how to measure the two times, and how many database connections the workers need.\n\n**What a worker costs:**\n\n- **Idle**, its thread: a stack of 16MB of address space, of which only what it uses takes memory; and its own copy of each top-level constant it has read, made on the first request there to read it. [`limits.shared`](limits.md#shared) counts those copies for every worker the server may have (`maximum`, for a range), `bytes` (such as an embedded file's) once for them all, so more workers can take a server over it: it refuses to start (E0720), naming the fixes. A worker holds no request's values between requests.\n- **Running a request**, up to [`limits.memory`](limits.md#memory) more for the request's Skate values, so the workers × `limits.memory` is the most the requests can hold at once: 96 × 128MB is 12GB, though most requests use far less.\n- **Open files**: 4 for each worker it may have, for a SQLite file and the files beside it or a connection to a database server, in what the server checks it may open as it starts (E0735, beside [`connections.maximum`](#connections.maximum)).\n\nWorkers above `minimum` stop after 10 seconds with nothing to do.",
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
                details: "A WebSocket or an event stream isn't one of them once the server holds it: those have their own maxima, [`websockets.maximum`](websockets.md#maximum) and [`eventStreams.maximum`](event-streams.md#maximum), and an event stream's connection closes when its stream ends. `stall` is the only limit on how long the server waits to write: a client that stops reading a response, an event stream or a WebSocket's messages is given up on after it. TCP keepalive is on for every connection, so one whose client vanished without closing it is found.",
            },
            Setting {
                name: "shutdown_timeout",
                kind: Kind::Duration,
                default: Some("'30s'"),
                development: None,
                doc: "On shutdown, how long to let running and waiting requests finish\nbefore stopping anyway.",
                details: "",
            },
        ],
    },
    Section {
        name: "limits",
        doc: "What the program may use. A request over its time or memory is stopped\nwith an error (500), or for the body refused (413); a server whose\nconstants would take more than `shared` doesn't start.",
        details: "",
        settings: &[
            Setting {
                name: "time",
                kind: Kind::TimeLimit,
                default: Some("'30s'"),
                development: None,
                doc: "Wall-clock time for running the request: one value, or\n`{ default = '30s', maximum = '2m' }` to let a request raise its own\nup to `maximum` with `setLimits`.",
                details: "One value is both the default and the maximum, so no request may raise it, and a `setLimits` asking for more panics. With a table, each request starts with `default`, and [`setLimits`](../../std/process.md#setLimits) may raise it as far as `maximum`, counted from when the request started; lowering it is always allowed. `maximum` must be at least `default` (E0703). The server waits `server.queue.wait` + `maximum` + 5 seconds for a request before it gives up on its worker, so a raised `maximum` makes a stuck worker take that much longer to be replaced.",
            },
            Setting {
                name: "memory",
                kind: Kind::MemoryLimit,
                default: Some("'128MB'"),
                development: None,
                doc: "Memory for the request's Skate values (not the whole process's): one\nvalue, or `{ default = '128MB', maximum = '512MB' }` to let a request\nraise its own up to `maximum` with `setLimits`.",
                details: "One value is both the default and the maximum, as for [`time`](#time). A request's [`body`](#body) counts under `default`, since it's charged before any code could raise the limit. At most, every worker may hold a request at `maximum` at once: plan the machine's memory as `server.workers`' most × `maximum`, beside [`shared`](#shared).",
            },
            Setting {
                name: "shared",
                kind: Kind::Size,
                default: Some("'256MB'"),
                development: None,
                doc: "Memory for the top-level constants, which every request shares instead\nof counting them under `memory`: each worker keeps its own copy, and\n`bytes` (such as an embedded file's) are kept once for all of them.\nChecked as the server starts, which refuses to if they'd take more.",
                details: "Computing them, as the server starts and on each reload, may take as much as `shared`, or 512MB if that's more, and 60 seconds whatever [`time`](#time) says: a load that goes past either stops the server starting, and a load that needs more memory needs a larger `shared`.",
            },
            Setting {
                name: "body",
                kind: Kind::Size,
                default: Some("'8MB'"),
                development: None,
                doc: "The largest request body accepted. A larger one is answered with 413\nContent Too Large, before any of it is read when its `Content-Length`\nsays so. A body is counted under `memory` too, so it can't be more\nthan `memory` (its `default`), nor than `bodies`.",
                details: "",
            },
            Setting {
                name: "bodies",
                kind: Kind::Size,
                default: Some("'256MB'"),
                development: None,
                doc: "Memory for the bodies of every request at once, those arriving and\nthose waiting or running. A request whose body doesn't fit in what's\nleft is answered with 503 Service Unavailable and `Retry-After`. At\nleast `body`.",
                details: "Space is set aside from a body's `Content-Length` before it's read, or as a body without one arrives, and given back when the request is answered. It bounds what clients sending bodies at once can make the server hold, which `body` alone doesn't: a thousand connections each sending 8MB would be 8GB.",
            },
            Setting {
                name: "minimumUploadPerSecond",
                kind: Kind::Size,
                default: Some("'8KB'"),
                development: None,
                doc: "How fast a request's body must arrive, on average, once it has been\narriving for 30 seconds. A slower one is answered with 408 Request\nTimeout and its connection closed.",
                details: "An upload is the request's [`body`](#body), which counts under [`bodies`](#bodies) while it arrives. Up to 30 seconds in, any speed is accepted, so a body of up to 240KB at the default is never checked; past that, a body must have arrived at this many bytes for each second since it began. The slowest body accepted takes `body` divided by this, and 30 seconds more: about 17 minutes for an 8MB body at the defaults. It applies only while a body is arriving, so never to a `GET`, and never to a response, which [`server.connections.stall`](server.md#connections.stall) covers. The time a body takes to arrive doesn't count under [`time`](#time), which is for running the request.",
            },
        ],
    },
    Section {
        name: WEBSOCKETS,
        doc: "WebSocket connections, which the server holds open on its own threads\nbetween messages, with no worker waiting on them. Read once, as the\nserver starts. At most they take `maximum` × (about 6KB + `state` +\n`buffer`): 278MB with these defaults, if every client were stalled at\nboth limits, and about 6MB when they're idle.",
        details: "How the server speaks the protocol, and the check of open files it makes as it starts, are on [*Profiles and parameters*](../profiles.md). Accepting a connection and handling its messages is [*WebSockets*](../../std/http/websocket.md#websockets).",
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
                doc: "The largest message a client may send, its fragments joined. The\nconnection is closed with 1009 (message too big) as soon as the\nfragment that passes it arrives, so it's never held whole.",
                details: "",
            },
            Setting {
                name: "state",
                kind: Kind::Size,
                default: Some("'16KB'"),
                development: None,
                doc: "The largest state a connection's handler may keep between messages,\nonce handlers are written in Skate. Over it, the connection is closed\nwith 1011 (internal error).",
                details: "",
            },
            Setting {
                name: "buffer",
                kind: Kind::Size,
                default: Some("'256KB'"),
                development: None,
                doc: "How much may wait to be sent to one client that's reading slowly.\nPast it, the connection is closed with 1013 (try again later), rather\nthan messages dropped: a client that reconnects reads the current\nstate, and one that silently missed some would be wrong.",
                details: "",
            },
            Setting {
                name: "ping",
                kind: Kind::Duration,
                default: Some("'30s'"),
                development: None,
                doc: "How long a connection may be silent before the server pings it. With\nnothing from the client for as long again, it's taken to be gone and\nthe connection is closed.",
                details: "",
            },
        ],
    },
    Section {
        name: EVENT_STREAMS,
        doc: "Event streams (server-sent events, what a browser's `EventSource`\nreads), which the server holds open on its own threads with no worker\nwaiting on them, as it holds WebSockets. A stream's state is held to\n`websockets.state`. Read once, as the server starts. At most they take\n`maximum` × (about 6KB + `websockets.state` + `buffer`).",
        details: "",
        settings: &[
            Setting {
                name: "maximum",
                kind: Kind::Count,
                default: Some("1024"),
                development: None,
                doc: "How many may be open at once. One more is answered with 503 Service\nUnavailable. Each is an open file, counted with `websockets.maximum` in\nthe server's check as it starts that the process may open enough\n(`ulimit -n`).",
                details: "",
            },
            Setting {
                name: "buffer",
                kind: Kind::Size,
                default: Some("'256KB'"),
                development: None,
                doc: "How much may wait to be sent to one client that's reading slowly.\nPast it, the stream is ended rather than messages dropped: the\nbrowser reconnects by itself and reads the current state.",
                details: "",
            },
            Setting {
                name: "ping",
                kind: Kind::Duration,
                default: Some("'30s'"),
                development: None,
                doc: "How long a stream may go with nothing sent before the server sends a\ncomment line, which the browser ignores: a proxy doesn't close the\nstream as idle, and a client that has gone is found.",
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
                name: "minimum_level",
                kind: Kind::Level,
                default: Some("'info'"),
                development: Some("'debug'"),
                doc: "The least an entry may matter and still be written: `'debug'`,\n`'info'`, `'warning'` or `'error'`. The development profile keeps\neverything.",
                details: "",
            },
            Setting {
                name: "requests",
                kind: Kind::Boolean,
                default: Some("false"),
                development: Some("true"),
                doc: "Whether every request gets an entry when it's answered (`GET /entries\n200 3ms`), and every WebSocket one as it opens and one as it ends. One\nanswered with 500 or above always does. Off in production, where a\nreverse proxy usually keeps the access log.",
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
            doc: "How many timers may wait at once, across every `Timers` value. Setting\none more panics in the run that sets it. Each costs its key and its\ncontext, a few hundred bytes. Read as the server starts.",
            details: "",
        }],
    },
    Section {
        name: "subscriptions",
        doc: "The channels the program subscribes to with `@skate.channel`. The server\nholds one connection per Redis server for them and always reads it;\neach message waits its turn in its channel's buffer. Read once, as the\nserver starts. At most they hold `maximum` × `buffer`, if every channel\nwere stalled at once.",
        details: "",
        settings: &[
            Setting {
                name: "maximum",
                kind: Kind::Count,
                default: Some("10000"),
                development: None,
                doc: "How many channels may be subscribed at once in a process. One more\npanics in the run that subscribes, so a loop that subscribes per user\nand never unsubscribes fails loudly instead of growing.",
                details: "",
            },
            Setting {
                name: "message",
                kind: Kind::Size,
                default: Some("'64KB'"),
                development: None,
                doc: "The largest message delivered. A larger one isn't, and counts as\nlost: the channel's `onMissed` runs. Publish an id and let the handler\nread the rest, rather than raising this.",
                details: "",
            },
            Setting {
                name: "buffer",
                kind: Kind::Size,
                default: Some("'1MB'"),
                development: None,
                doc: "How much may wait for its turn on one channel while its handler runs\nfor the messages before. Past it, what's waiting is dropped and the\nchannel's `onMissed` runs next, rather than the server's connection\nbeing left unread.",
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
                doc: "The file holding the server's process id while it runs, written\nwhenever this is set, in the foreground too. The server keeps it\nlocked, so a second one with the same file refuses to start, and\nremoves it when it stops. `skate serve stop` and `skate serve status`\nfind the server through it.",
                details: "",
            },
            Setting {
                name: "logFile",
                kind: Kind::File("/var/log/app/app.log"),
                default: None,
                development: None,
                doc: "Where a server started with `-d` writes its log, and anything else on\nits standard output and error, adding to the end. Made readable by its\nowner and group only. SIGUSR1 makes the server open it again, after\nlog rotation has moved it away. In the foreground the log stays on\nstandard error.",
                details: "",
            },
            Setting {
                name: "rotateLog",
                kind: Kind::Rotation,
                default: None,
                development: None,
                doc: "How often a server started with `-d` starts a new `logFile`: `'1h'`,\n`'2h'`, `'3h'`, `'4h'`, `'6h'`, `'8h'` or `'12h'`, or a whole number of\ndays (`'1d'`, `'7d'`). Boundaries are in UTC, counted from midnight:\n`'6h'` rotates at 00:00, 06:00, 12:00 and 18:00, `'1d'` at 00:00, and\n`'7d'` every seven days counted from 1 January 1970. The old file is\nrenamed for the period it holds, `app.log.2026-11-16` (hourly,\n`app.log.2026-11-16T09`), then compressed to `app.log.2026-11-16.gz`.\nNeeds `keepLogs`. Use this or logrotate, not both. Not set: the server\nnever rotates its log.",
                details: "",
            },
            Setting {
                name: "keepLogs",
                kind: Kind::Count,
                default: None,
                development: None,
                doc: "How many compressed logs `rotateLog` keeps beside `logFile`: older\nones are deleted after each rotation, and as the server starts.\nRequired with `rotateLog`.",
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
        doc: "The host names this profile also answers to and the origins it also\ntrusts, added to the top-level `[http] hosts` and `trustedOrigins`,\nand the proxies in front of it.",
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
