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
    /// A table of its own settings.
    Table(&'static [Setting]),
}

#[derive(Debug)]
pub(crate) struct Setting {
    pub name: &'static str,
    pub kind: Kind,
    /// The default as written in TOML; `None` when it depends on the
    /// machine (said in `doc`).
    pub default: Option<&'static str>,
    pub doc: &'static str,
}

#[derive(Debug)]
pub(crate) struct Section {
    pub name: &'static str,
    pub doc: &'static str,
    pub settings: &'static [Setting],
}

const QUEUE: &[Setting] = &[
    Setting {
        name: "capacity",
        kind: Kind::Count,
        default: Some("256"),
        doc: "how many requests may wait for a worker. When the queue is\nfull, a new request is answered at once with 503 Service Unavailable.",
    },
    Setting {
        name: "wait",
        kind: Kind::Duration,
        default: Some("'10s'"),
        doc: "how long a request may wait for a worker. One that waited\nlonger is answered with 503 without running.",
    },
];

pub(crate) const SECTIONS: &[Section] = &[
    Section {
        name: "project",
        doc: "Where the project's code is.",
        settings: &[
            Setting {
                name: "source",
                kind: Kind::Path,
                default: Some("'src'"),
                doc: "The directory of the project's .sk8 files, relative to this file.\nImports are resolved from it.",
            },
            Setting {
                name: "entrypoint",
                kind: Kind::Path,
                default: Some("'index.sk8'"),
                doc: "The file `skate serve` starts from, relative to `source`. It exports\n`main`.",
            },
        ],
    },
    Section {
        name: "server",
        doc: "How `skate serve` listens and runs requests.",
        settings: &[
            Setting {
                name: "address",
                kind: Kind::Address,
                default: Some("'127.0.0.1:8080'"),
                doc: "Where to listen: a TCP address ('127.0.0.1:8080', '0.0.0.0:80',\n'[::1]:8080'), or a Unix socket ('unix:/run/app.sock'). Run behind a\nreverse proxy that handles TLS.",
            },
            Setting {
                name: "workers",
                kind: Kind::Workers,
                default: None,
                doc: "How many requests run at once, each on its own worker thread: a number,\nor { minimum = 2, maximum = 16 } to start with the minimum and add\nworkers while requests are waiting. The default is the number of CPU\ncores.",
            },
            Setting {
                name: "queue",
                kind: Kind::Table(QUEUE),
                default: Some("{ capacity = 256, wait = '10s' }"),
                doc: "Requests waiting for a worker:",
            },
            Setting {
                name: "shutdown_timeout",
                kind: Kind::Duration,
                default: Some("'30s'"),
                doc: "On shutdown, how long to let running and waiting requests finish\nbefore stopping anyway.",
            },
        ],
    },
    Section {
        name: "limits",
        doc: "What one request may use. A request over a limit is stopped with an\nerror (500), or for the body refused (413).",
        settings: &[
            Setting {
                name: "time",
                kind: Kind::Duration,
                default: Some("'30s'"),
                doc: "Wall-clock time for running the request.",
            },
            Setting {
                name: "memory",
                kind: Kind::Size,
                default: Some("'128MB'"),
                doc: "Memory for the request's Skate values (not the whole process's).",
            },
            Setting {
                name: "body",
                kind: Kind::Size,
                default: Some("'8MB'"),
                doc: "The largest request body accepted.",
            },
        ],
    },
];

/// The annotated `skate.toml`: every setting with what it does and, as
/// a comment, its default.
pub(crate) fn example() -> String {
    let mut out = String::from(
        "# skate.toml: a Skate project's settings.\n#\n# Every setting is optional: an empty file works. The values below,\n# commented out, are the defaults; uncomment a line to change it.\n",
    );
    for section in SECTIONS {
        out.push('\n');
        comment(&mut out, section.doc);
        out.push_str(&format!("[{}]\n", section.name));
        for setting in section.settings {
            out.push('\n');
            comment(&mut out, setting.doc);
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
            match setting.default {
                Some(default) => out.push_str(&format!("# {} = {default}\n", setting.name)),
                None => out.push_str(&format!("# {} = 4\n", setting.name)),
            }
        }
    }
    out
}

fn comment(out: &mut String, text: &str) {
    for line in text.lines() {
        out.push_str("# ");
        out.push_str(line);
        out.push('\n');
    }
}
