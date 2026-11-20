//! Every setting `skate.toml` knows, with its default and what it does.
//! The parser, the checks and the annotated example all come from here,
//! so they can't disagree.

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
    /// A table of its own settings.
    Table(&'static [Setting]),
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
    pub doc: &'static str,
}

#[derive(Debug)]
pub(crate) struct Section {
    pub name: &'static str,
    pub doc: &'static str,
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
        doc: "how many requests may wait for a worker. When the queue is\nfull, a new request is answered at once with 503 Service Unavailable.",
    },
    Setting {
        name: "wait",
        kind: Kind::Duration,
        default: Some("'10s'"),
        development: None,
        doc: "how long a request may wait for a worker. One that waited\nlonger is answered with 503 without running.",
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
    doc: "The script's file, relative to `[project] source`, as `entrypoint` is:\na `.sk8` file that exports `main`.",
};

/// What a declared script may do beyond the program's own grants, for
/// that script only.
pub(crate) const SCRIPT_SECTIONS: &[Section] = &[
    Section {
        name: "files",
        doc: "Files this script may also open, added to `[files]` and the profile's\nown when it runs.",
        settings: &[READ, WRITE],
    },
    Section {
        name: "network",
        doc: "Where this script may also connect, added to `[network]` and the\nprofile's own when it runs.",
        settings: &[DESTINATIONS],
    },
    Section {
        name: "commands",
        doc: "Programs this script may also run, added to `[commands]` and the\nprofile's own when it runs.",
        settings: &[RUN],
    },
    Section {
        name: DAEMON,
        doc: "Where `skate run -d` keeps this script's files, relative to the\nprofile's `workingDirectory`. Without them, `-d` takes `--log` and\n`--pid-file`; with them, those flags are refused.",
        settings: &[
            Setting {
                name: "logFile",
                kind: Kind::File("/var/log/app/prune.log"),
                default: None,
                development: None,
                doc: "Where the script writes its log and its standard output and error in\nthe background, adding to the end. Its last line says how it ended.",
            },
            Setting {
                name: "pidFile",
                kind: Kind::File("/run/app/prune.pid"),
                default: None,
                development: None,
                doc: "The file holding the script's process id while it runs, locked, so\na second launch is refused while the first runs.",
            },
        ],
    },
];

/// The sections at the top of the file: what the program is, the same in
/// every deployment. `[profiles]` is read on its own.
pub(crate) const SECTIONS: &[Section] = &[
    Section {
        name: "project",
        doc: "Where the project's code is. The same in every profile.",
        settings: &[
            SKATE,
            Setting {
                name: "source",
                kind: Kind::Path,
                default: Some("'src'"),
                development: None,
                doc: "The directory of the project's .sk8 files, relative to this file.\nImports are resolved from it.",
            },
            Setting {
                name: "entrypoint",
                kind: Kind::Path,
                default: Some("'index.sk8'"),
                development: None,
                doc: "The file `skate serve` starts from, relative to `source`. It exports\n`app`, the `Application` the server serves.",
            },
        ],
    },
    Section {
        name: "network",
        doc: "Where the program may connect, for every profile: HTTP requests and\ndatabases over the network.",
        settings: &[DESTINATIONS],
    },
    Section {
        name: "files",
        doc: "The files the program may open while it runs, for every profile. With\nnone, it opens no file at all. An entry ending in `/` is a folder and\neverything in it; any other is one file. Relative entries start at\nthe profile's `workingDirectory`.",
        settings: &[READ, WRITE],
    },
    Section {
        name: "http",
        doc: "Which other sites' pages may send the program requests that change\nsomething, for every profile.",
        settings: &[TRUSTED_ORIGINS],
    },
    Section {
        name: "commands",
        doc: "The programs the program may run with `Command`, for every profile.\nWith none, it runs no program at all. A program, once started, is\noutside every check Skate makes: it reads any file its user can and\nconnects anywhere. This list says which programs, not what they do.",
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
};

/// `[network] destinations`: every outbound connection, an HTTP request
/// or a database over the network, goes to one of these, or isn't made.
/// A profile's list adds to the top-level one.
pub(crate) const DESTINATIONS: Setting = Setting {
    name: "destinations",
    kind: Kind::Destinations,
    default: Some("[]"),
    development: None,
    doc: "Where the program may connect, each a scheme, host and optional port:\n'https://api.stripe.com', 'http://localhost:4010',\n'postgres://db.internal', 'redis://cache.internal'. A leading `*.`\nallows every subdomain ('https://*.amazonaws.com'), and 'https://*'\nany public HTTPS host (never a private address). With none, the\nprogram connects nowhere. A profile's list adds to this one.",
};

/// `[files] read`: files and folders the program may read while it runs.
pub(crate) const READ: Setting = Setting {
    name: "read",
    kind: Kind::Files,
    default: Some("[]"),
    development: None,
    doc: "Files and folders the program may read: 'templates/',\n'/etc/ssl/certs/internal-ca.pem'. A database listed here is opened\nfor reading only, and never created. A profile's list adds to this one.",
};

/// `[files] write`: files and folders the program may read, create,
/// change and delete while it runs.
pub(crate) const WRITE: Setting = Setting {
    name: "write",
    kind: Kind::Files,
    default: Some("[]"),
    development: None,
    doc: "Files and folders the program may read, create, change and delete:\n'guestbook.sqlite', 'uploads/'. A database's entry covers SQLite's own\nfiles beside it (`-journal`, `-wal`, `-shm`). A profile's list adds to\nthis one.",
};

/// `[commands] run`: every program `Command.configure` may be given. A
/// profile's list adds to the top-level one, and a script's to both.
pub(crate) const RUN: Setting = Setting {
    name: "run",
    kind: Kind::Commands,
    default: Some("[]"),
    development: None,
    doc: "Programs the program may run, each a bare name ('git'), found on\n`PATH` once as the server starts and never looked up again, or an\nabsolute path ('/usr/bin/convert'). `Command.configure` must be given\nexactly an entry. No patterns, `~` or `..`. A listed program that\nisn't found refuses the start. A profile's list adds to this one.",
};

/// `[profiles.<name>.commands] maximum`: how many programs may run at
/// once in one process.
pub(crate) const COMMANDS_MAXIMUM: Setting = Setting {
    name: "maximum",
    kind: Kind::Count,
    default: Some("4"),
    development: None,
    doc: "How many programs may run at once in this process. One more is a\n`StartError` at once, without waiting.",
};

/// `[http] trustedOrigins`: other sites whose pages may send requests
/// that change something (`Routes`'s cross-origin check passes them). A
/// profile's list adds to the top-level one.
pub(crate) const TRUSTED_ORIGINS: Setting = Setting {
    name: "trustedOrigins",
    kind: Kind::Origins,
    default: Some("[]"),
    development: None,
    doc: "Other sites whose pages may send this program requests that change\nsomething (a `POST` from a form there), each as the browser names it in\n`Origin`: 'https://admin.example.com', 'http://localhost:5173'. Every\nother cross-origin request but a `GET`, `HEAD` or `OPTIONS` is refused\nwith 403. A profile's list adds to this one.",
};

/// `[profiles.<name>.http] trustedProxies`: the peers whose
/// `forwardedHeader` names the client. Per profile only, since the
/// proxies in front of a server differ by deployment.
pub(crate) const TRUSTED_PROXIES: Setting = Setting {
    name: "trustedProxies",
    kind: Kind::Proxies,
    default: Some("[]"),
    development: None,
    doc: "The proxies in front of this server, such as nginx: addresses\n('127.0.0.1'), ranges ('10.0.0.0/8'), or 'unix' for whatever connects\nto the server's own Unix socket. A request from one of them has its\nclient read from `forwardedHeader`, right to left, skipping the\nproxies, and its scheme from `x-forwarded-proto` (or `proto=`). From\nany other peer the headers are ignored, since anyone can write them:\nthe client is the peer, and none over a Unix socket. Needs\n`forwardedHeader`.",
};

/// `[profiles.<name>.http] forwardedHeader`: the one header the trusted
/// proxies set. No default: the operator says what their proxy sends.
pub(crate) const FORWARDED_HEADER: Setting = Setting {
    name: "forwardedHeader",
    kind: Kind::ForwardedHeader,
    default: None,
    development: None,
    doc: "The header `trustedProxies` set to name the client: 'x-forwarded-for'\n(nginx, HAProxy, most load balancers) or 'forwarded' (RFC 7239). Only\nthis one is read, so a client can't send the other past the proxy.\nRequired with `trustedProxies`, and has no default.",
};

/// A profile's settings outside any section: `[profiles.production]
/// workingDirectory`.
pub(crate) const PROFILE_SETTINGS: &[Setting] = &[WORKING_DIRECTORY];

/// `[profiles.<name>] workingDirectory`: where relative paths the program
/// opens while it runs (a SQLite file) start from.
pub(crate) const WORKING_DIRECTORY: Setting = Setting {
    name: "workingDirectory",
    kind: Kind::Directory,
    default: None,
    development: None,
    doc: "The folder that relative paths the program opens while it runs start\nfrom, such as the file in 'sqlite:guestbook.sqlite': absolute, or\nrelative to the default. The default is the folder holding this file,\nor the folder holding the `.sk8r` when running one that `skate build`\nwrote; never the directory the server was started in. `~` isn't\nexpanded. Paths in `embedFile` don't use it: they're read when the\nprogram is compiled, from the folder holding this file.",
};

/// The sections of a profile: how one deployment runs.
pub(crate) const PROFILE_SECTIONS: &[Section] = &[
    Section {
        name: "server",
        doc: "How `skate serve` listens and runs requests.",
        settings: &[
            Setting {
                name: "address",
                kind: Kind::Address,
                default: Some("'127.0.0.1:8080'"),
                development: None,
                doc: "Where to listen: a TCP address ('127.0.0.1:8080', '0.0.0.0:80',\n'[::1]:8080'), or a Unix socket ('unix:/run/app.sock'). Run behind a\nreverse proxy that handles TLS.",
            },
            Setting {
                name: "workers",
                kind: Kind::Workers,
                default: None,
                development: None,
                doc: "How many requests run at once, each on its own worker thread: a number,\nor { minimum = 2, maximum = 16 } to start with the minimum and add\nworkers while requests are waiting. The default is the number of CPU\ncores.",
            },
            Setting {
                name: "queue",
                kind: Kind::Table(QUEUE),
                default: Some("{ capacity = 256, wait = '10s' }"),
                development: None,
                doc: "Requests waiting for a worker:",
            },
            Setting {
                name: "shutdown_timeout",
                kind: Kind::Duration,
                default: Some("'30s'"),
                development: None,
                doc: "On shutdown, how long to let running and waiting requests finish\nbefore stopping anyway.",
            },
        ],
    },
    Section {
        name: "limits",
        doc: "What the program may use. A request over its time or memory is stopped\nwith an error (500), or for the body refused (413); a server whose\nconstants would take more than `shared` doesn't start.",
        settings: &[
            Setting {
                name: "time",
                kind: Kind::Duration,
                default: Some("'30s'"),
                development: None,
                doc: "Wall-clock time for running the request.",
            },
            Setting {
                name: "memory",
                kind: Kind::Size,
                default: Some("'128MB'"),
                development: None,
                doc: "Memory for the request's Skate values (not the whole process's).",
            },
            Setting {
                name: "shared",
                kind: Kind::Size,
                default: Some("'256MB'"),
                development: None,
                doc: "Memory for the top-level constants, which every request shares instead\nof counting them under `memory`: each worker keeps its own copy, and\n`bytes` (such as an embedded file's) are kept once for all of them.\nChecked as the server starts, which refuses to if they'd take more.",
            },
            Setting {
                name: "body",
                kind: Kind::Size,
                default: Some("'8MB'"),
                development: None,
                doc: "The largest request body accepted.",
            },
        ],
    },
    Section {
        name: WEBSOCKETS,
        doc: "WebSocket connections, which the server holds open on its own threads\nbetween messages, with no worker waiting on them. Read once, as the\nserver starts. At most they take `maximum` × (about 6KB + `state` +\n`buffer`): 278MB with these defaults, if every client were stalled at\nboth limits, and about 6MB when they're idle.",
        settings: &[
            Setting {
                name: "maximum",
                kind: Kind::Count,
                default: Some("1024"),
                development: None,
                doc: "How many may be open at once. One more handshake is answered with 503\nService Unavailable. Each connection is an open file, so the server\nchecks as it starts that the process may open enough (`ulimit -n`).",
            },
            Setting {
                name: "message",
                kind: Kind::Size,
                default: Some("'64KB'"),
                development: None,
                doc: "The largest message a client may send, its fragments joined. The\nconnection is closed with 1009 (message too big) as soon as the\nfragment that passes it arrives, so it's never held whole.",
            },
            Setting {
                name: "state",
                kind: Kind::Size,
                default: Some("'16KB'"),
                development: None,
                doc: "The largest state a connection's handler may keep between messages,\nonce handlers are written in Skate. Over it, the connection is closed\nwith 1011 (internal error).",
            },
            Setting {
                name: "buffer",
                kind: Kind::Size,
                default: Some("'256KB'"),
                development: None,
                doc: "How much may wait to be sent to one client that's reading slowly.\nPast it, the connection is closed with 1013 (try again later), rather\nthan messages dropped: a client that reconnects reads the current\nstate, and one that silently missed some would be wrong.",
            },
            Setting {
                name: "ping",
                kind: Kind::Duration,
                default: Some("'30s'"),
                development: None,
                doc: "How long a connection may be silent before the server pings it. With\nnothing from the client for as long again, it's taken to be gone and\nthe connection is closed.",
            },
        ],
    },
    Section {
        name: EVENT_STREAMS,
        doc: "Event streams (server-sent events, what a browser's `EventSource`\nreads), which the server holds open on its own threads with no worker\nwaiting on them, as it holds WebSockets. A stream's state is held to\n`websockets.state`. Read once, as the server starts. At most they take\n`maximum` × (about 6KB + `websockets.state` + `buffer`).",
        settings: &[
            Setting {
                name: "maximum",
                kind: Kind::Count,
                default: Some("1024"),
                development: None,
                doc: "How many may be open at once. One more is answered with 503 Service\nUnavailable. Each is an open file, counted with `websockets.maximum` in\nthe server's check as it starts that the process may open enough\n(`ulimit -n`).",
            },
            Setting {
                name: "buffer",
                kind: Kind::Size,
                default: Some("'256KB'"),
                development: None,
                doc: "How much may wait to be sent to one client that's reading slowly.\nPast it, the stream is ended rather than messages dropped: the\nbrowser reconnects by itself and reads the current state.",
            },
            Setting {
                name: "ping",
                kind: Kind::Duration,
                default: Some("'30s'"),
                development: None,
                doc: "How long a stream may go with nothing sent before the server sends a\ncomment line, which the browser ignores: a proxy doesn't close the\nstream as idle, and a client that has gone is found.",
            },
        ],
    },
    Section {
        name: "log",
        doc: "The log: one entry per line on standard error.",
        settings: &[
            Setting {
                name: "minimum_level",
                kind: Kind::Level,
                default: Some("'info'"),
                development: Some("'debug'"),
                doc: "The least an entry may matter and still be written: 'debug', 'info',\n'warning' or 'error'. The development profile keeps everything.",
            },
            Setting {
                name: "requests",
                kind: Kind::Boolean,
                default: Some("false"),
                development: Some("true"),
                doc: "Whether every request gets an entry when it's answered (`GET /entries\n200 3ms`), and every WebSocket one as it opens and one as it ends. One\nanswered with 500 or above always does. Off in production, where a\nreverse proxy usually keeps the access log.",
            },
        ],
    },
    Section {
        name: "timers",
        doc: "The timers the program sets with `Timers` from `@skate.process`, which\nthe process keeps in memory until each one runs.",
        settings: &[Setting {
            name: "maximum",
            kind: Kind::Count,
            default: Some("100000"),
            development: None,
            doc: "How many timers may wait at once, across every `Timers` value. Setting\none more panics in the run that sets it. Each costs its key and its\ncontext, a few hundred bytes. Read as the server starts.",
        }],
    },
    Section {
        name: "subscriptions",
        doc: "The channels the program subscribes to with `@skate.channel`. The server\nholds one connection per Redis server for them and always reads it;\neach message waits its turn in its channel's buffer. Read once, as the\nserver starts. At most they hold `maximum` × `buffer`, if every channel\nwere stalled at once.",
        settings: &[
            Setting {
                name: "maximum",
                kind: Kind::Count,
                default: Some("10000"),
                development: None,
                doc: "How many channels may be subscribed at once in a process. One more\npanics in the run that subscribes, so a loop that subscribes per user\nand never unsubscribes fails loudly instead of growing.",
            },
            Setting {
                name: "message",
                kind: Kind::Size,
                default: Some("'64KB'"),
                development: None,
                doc: "The largest message delivered. A larger one isn't, and counts as\nlost: the channel's `onMissed` runs. Publish an id and let the handler\nread the rest, rather than raising this.",
            },
            Setting {
                name: "buffer",
                kind: Kind::Size,
                default: Some("'1MB'"),
                development: None,
                doc: "How much may wait for its turn on one channel while its handler runs\nfor the messages before. Past it, what's waiting is dropped and the\nchannel's `onMissed` runs next, rather than the server's connection\nbeing left unread.",
            },
        ],
    },
    Section {
        name: DAEMON,
        doc: "Running in the background, with `skate serve -d`. Optional, in a profile\nyou declare too: without `pidFile` and `logFile`, `-d` is refused.\nRelative paths start at the profile's `workingDirectory`.",
        settings: &[
            Setting {
                name: "pidFile",
                kind: Kind::File("/run/app/app.pid"),
                default: None,
                development: None,
                doc: "The file holding the server's process id while it runs, written\nwhenever this is set, in the foreground too. The server keeps it\nlocked, so a second one with the same file refuses to start, and\nremoves it when it stops. `skate serve stop` and `skate serve status`\nfind the server through it.",
            },
            Setting {
                name: "logFile",
                kind: Kind::File("/var/log/app/app.log"),
                default: None,
                development: None,
                doc: "Where a server started with `-d` writes its log, and anything else on\nits standard output and error, adding to the end. Made readable by its\nowner and group only. SIGUSR1 makes the server open it again, after\nlog rotation has moved it away. In the foreground the log stays on\nstandard error.",
            },
            Setting {
                name: "rotateLog",
                kind: Kind::Rotation,
                default: None,
                development: None,
                doc: "How often a server started with `-d` starts a new `logFile`: '1h',\n'2h', '3h', '4h', '6h', '8h' or '12h', or a whole number of days ('1d',\n'7d'). Boundaries are in UTC, counted from midnight: '6h' rotates at\n00:00, 06:00, 12:00 and 18:00, '1d' at 00:00, and '7d' every seven\ndays counted from 1 January 1970. The old file is renamed for the\nperiod it holds, `app.log.2026-11-16` (hourly,\n`app.log.2026-11-16T09`), then compressed to `app.log.2026-11-16.gz`.\nNeeds `keepLogs`. Use this or logrotate, not both. Not set: the server\nnever rotates its log.",
            },
            Setting {
                name: "keepLogs",
                kind: Kind::Count,
                default: None,
                development: None,
                doc: "How many compressed logs `rotateLog` keeps beside `logFile`: older\nones are deleted after each rotation. Required with `rotateLog`.",
            },
        ],
    },
    Section {
        name: "network",
        doc: "Where this profile may also connect, such as a local mock in\ndevelopment. Added to the top-level `[network] destinations`.",
        settings: &[DESTINATIONS],
    },
    Section {
        name: "files",
        doc: "Files this profile may also open, such as a development scratch\nfolder. Added to the top-level `[files] read` and `write`.",
        settings: &[READ, WRITE],
    },
    Section {
        name: "http",
        doc: "Which origins this profile also trusts, added to the top-level\n`[http] trustedOrigins`, and the proxies in front of it.",
        settings: &[TRUSTED_ORIGINS, TRUSTED_PROXIES, FORWARDED_HEADER],
    },
    Section {
        name: "commands",
        doc: "The programs this profile may also run, added to the top-level\n`[commands] run`, and how many may run at once.",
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
    comment(
        &mut out,
        "How the program runs differs by deployment, so the rest is set per\nprofile. `skate serve --profile <name>` picks one, and `production` is\nthe default; `development` adds detailed error pages. You may declare\nmore (`[profiles.qa.server]` and so on), and a profile you declare must\nset every setting itself: only these two have defaults.",
    );
    out.push('\n');
    out.push_str(&format!("[profiles.{PRODUCTION}]\n"));
    settings(&mut out, PROFILE_SETTINGS, false);
    for section in PROFILE_SECTIONS {
        out.push('\n');
        comment(&mut out, section.doc);
        out.push_str(&format!("[profiles.{PRODUCTION}.{}]\n", section.name));
        settings(&mut out, section.settings, false);
    }
    out.push('\n');
    comment(
        &mut out,
        "The app's own values for this profile, which it reads with\n`ProfileParameters.decode(Parameters, ProfileParameters.read())` from\n`@skate.process`. Each profile lists its own, and `skate check` reads\nevery profile's against the type. This file is committed, so a\nsecret goes in an environment variable instead.",
    );
    out.push_str(&format!(
        "[profiles.{PRODUCTION}.parameters]\n# payments = 'live'\n"
    ));
    out.push('\n');
    comment(
        &mut out,
        "A script `skate run` knows by name (`skate run prune`), built into the\n`.sk8r` with the app. Its grants add to the program's for that script\nonly. A script that isn't declared still runs from a checkout, by its\npath, with the program's grants.",
    );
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
                out.push_str(&format!("{} = '{}'\n", setting.name, crate::toolchain()));
            }
            (_, Some(default)) => out.push_str(&format!("# {} = {default}\n", setting.name)),
            // No default to show: an example instead.
            (Kind::Directory, None) => {
                out.push_str(&format!("# {} = '/var/lib/app'\n", setting.name));
            }
            (Kind::File(example), None) => {
                out.push_str(&format!("# {} = '{example}'\n", setting.name));
            }
            (Kind::Rotation, None) => out.push_str(&format!("# {} = '1d'\n", setting.name)),
            (Kind::ForwardedHeader, None) => {
                out.push_str(&format!("# {} = 'x-forwarded-for'\n", setting.name));
            }
            (Kind::Count, None) => out.push_str(&format!("# {} = 14\n", setting.name)),
            (_, None) => out.push_str(&format!("# {} = 4\n", setting.name)),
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
