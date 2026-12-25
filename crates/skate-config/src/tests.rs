use super::*;
use skate_diagnostics::{Files, render_human};

/// Reads `text` for a test of other settings: a file without `skate`
/// isn't reported for leaving it out (E0718), which `skate_version` tests.
fn check(text: &str) -> (Config, String) {
    let mut files = Files::new();
    let file = files.add(FILE_NAME, text);
    let (config, mut diagnostics) = parse(text, file);
    diagnostics.retain(|d| d.code != "E0718");
    (config, render_human(&diagnostics, &files, false))
}

/// `text` read by Skate `running`: its diagnostics' codes and the file
/// with every safe fix applied.
fn read_as(text: &str, running: &str) -> (Vec<String>, String) {
    let mut files = Files::new();
    let file = files.add(FILE_NAME, text);
    let running = SkateVersion::parse(running).expect("a version");
    let (_, diagnostics) = parse_as(text, file, running);
    let codes = diagnostics.iter().map(|d| d.code.clone()).collect();
    let mut texts = std::collections::BTreeMap::from([(file, text.to_string())]);
    skate_fix_apply(&mut texts, &diagnostics);
    (codes, texts.remove(&file).expect("the text"))
}

/// The safe fixes applied, as `skate check --write` applies them
/// (`skate-fix` depends on this crate, so not through it).
fn skate_fix_apply(
    texts: &mut std::collections::BTreeMap<FileId, String>,
    diagnostics: &[Diagnostic],
) {
    for diagnostic in diagnostics {
        for help in &diagnostic.help {
            if help.applicability != Applicability::Mechanical {
                continue;
            }
            let mut edits = help.edits.clone();
            edits.sort_by_key(|e| std::cmp::Reverse(e.span.start));
            for edit in edits {
                let text = texts.get_mut(&edit.span.file).expect("a text");
                text.replace_range(edit.span.start..edit.span.end, &edit.replacement);
            }
        }
    }
}

// describes: "tools/skate-toml/project#skate"
#[test]
fn skate_names_the_oldest_version_that_runs_the_project() {
    // The same minor: runs. Before 1.0, any other minor is refused, newer
    // or older; from 1.0, a newer minor runs and a newer major doesn't.
    let runs = |wanted: &str, running: &str| {
        SkateVersion::parse(wanted)
            .unwrap()
            .runs_on(SkateVersion::parse(running).unwrap())
    };
    assert!(runs("0.1", "0.1"));
    assert!(!runs("0.1", "0.2"));
    assert!(!runs("0.2", "0.1"));
    assert!(runs("1.4", "1.4"));
    assert!(runs("1.4", "1.6"));
    assert!(!runs("1.6", "1.4"));
    assert!(!runs("1.4", "2.0"));
    assert!(!runs("0.9", "1.0"));
}

// describes: "tools/skate-toml/project#skate"
#[test]
fn skate_is_read_as_major_and_minor_only() {
    assert_eq!(
        SkateVersion::parse("1.4"),
        Ok(SkateVersion { major: 1, minor: 4 })
    );
    assert_eq!(
        SkateVersion::parse("0.10"),
        Ok(SkateVersion {
            major: 0,
            minor: 10
        })
    );
    for (text, why) in [
        ("1", "`1` isn't a Skate version"),
        (
            "1.4.2",
            "`1.4.2` names a patch release, and a project names only `MAJOR.MINOR`",
        ),
        ("latest", "`latest` isn't a Skate version"),
        ("1.04", "`1.04` isn't a Skate version"),
        ("1.", "`1.` isn't a Skate version"),
        ("v1.4", "`v1.4` isn't a Skate version"),
    ] {
        assert_eq!(SkateVersion::parse(text), Err(why.to_string()), "{text}");
    }
}

// describes: "tools/skate-toml/project#skate"
#[test]
fn skate_is_required_and_the_fix_adds_this_version() {
    // Under an existing `[project]`, and as a new heading when there's
    // none; the fixed file then reads without problems.
    let (codes, fixed) = read_as("[project]\nsource = 'app'\n", "0.1");
    assert_eq!(codes, ["E0718"]);
    assert_eq!(fixed, "[project]\nskate = '0.1'\nsource = 'app'\n");
    assert_eq!(read_as(&fixed, "0.1").0, Vec::<String>::new());

    // A past version: `make release` rewrites the current one's
    // `skate = 'X.Y'` everywhere, and this expectation with it.
    let (codes, fixed) = read_as("[network]\ndestinations = []\n", "0.2");
    assert_eq!(codes, ["E0718"]);
    assert_eq!(
        fixed,
        "[project]\nskate = '0.2'\n\n[network]\ndestinations = []\n"
    );
    assert_eq!(read_as(&fixed, "0.2").0, Vec::<String>::new());

    let (codes, fixed) = read_as("", "0.1");
    assert_eq!(codes, ["E0718"]);
    assert_eq!(fixed, "[project]\nskate = '0.1'\n\n");
    assert_eq!(read_as(&fixed, "0.1").0, Vec::<String>::new());

    // `[project]` as the file's last line, with no newline after it.
    let (_, fixed) = read_as("[project]", "0.1");
    assert_eq!(fixed, "[project]\nskate = '0.1'\n");
}

// describes: "tools/skate-toml/project#skate"
#[test]
fn a_malformed_skate_is_refused_saying_why() {
    for (value, problem) in [
        ("'1'", "`1` isn't a Skate version"),
        ("'1.4.2'", "`1.4.2` names a patch release"),
        ("'latest'", "`latest` isn't a Skate version"),
    ] {
        let (_, problems) = check(&format!("[project]\nskate = {value}\n"));
        assert!(problems.contains("E0703"), "{value}: {problems}");
        assert!(problems.contains(problem), "{value}: {problems}");
    }
    for value in ["0.1", "1", "true", "['0.1']"] {
        let (_, problems) = check(&format!("[project]\nskate = {value}\n"));
        assert!(problems.contains("E0702"), "{value}: {problems}");
        assert!(
            problems.contains("a version in quotes"),
            "{value}: {problems}"
        );
    }
}

// describes: "tools/skate-toml/project#skate"
#[test]
fn an_older_skate_refuses_the_project_naming_the_version_it_needs() {
    // A version before the one main carries, which the release's move
    // to the next one never rewrites, though still newer than 0.2.
    let text = "[project]\nskate = '0.3'\n";
    let mut files = Files::new();
    let file = files.add(FILE_NAME, text);
    let (_, diagnostics) = parse_as(text, file, SkateVersion { major: 0, minor: 2 });
    let shown = render_human(&diagnostics, &files, false);
    assert!(
        shown
            .contains("error[E0717]: this project needs Skate 0.3 or later, and this is Skate 0.2"),
        "{shown}"
    );
    assert!(shown.contains("install Skate 0.3 or later"), "{shown}");
    // No fix: lowering the version would claim what isn't so.
    assert!(diagnostics[0].help.iter().all(|h| h.edits.is_empty()));
    // From 1.0 too.
    let (codes, fixed) = read_as("[project]\nskate = '1.6'\n", "1.4");
    assert_eq!(codes, ["E0717"]);
    assert_eq!(fixed, "[project]\nskate = '1.6'\n");
}

// describes: "tools/skate-toml/project#skate"
#[test]
fn a_newer_skate_before_one_refuses_another_minor_and_the_fix_moves_it() {
    let text = "[project]\nskate = '0.1'\nsource = 'src'\n";
    let mut files = Files::new();
    let file = files.add(FILE_NAME, text);
    let (_, diagnostics) = parse_as(text, file, SkateVersion { major: 0, minor: 2 });
    let shown = render_human(&diagnostics, &files, false);
    assert!(
        shown
            .contains("error[E0717]: this project is written for Skate 0.1, and this is Skate 0.2"),
        "{shown}"
    );
    assert!(shown.contains("Before 1.0, each minor version"), "{shown}");
    // Spelt through `running`: a release moves every `skate = '…'`
    // naming the version it leaves, and these name 0.2 on purpose.
    let running = "0.2";
    let (codes, fixed) = read_as(text, running);
    assert_eq!(codes, ["E0717"]);
    assert_eq!(
        fixed,
        format!("[project]\nskate = '{running}'\nsource = 'src'\n")
    );
    assert_eq!(read_as(&fixed, running).0, Vec::<String>::new());
    // From 1.0 a newer minor runs, and a newer major is refused.
    assert_eq!(
        read_as("[project]\nskate = '1.4'\n", "1.6").0,
        Vec::<String>::new()
    );
    let (codes, fixed) = read_as("[project]\nskate = '1.4'\n", "2.0");
    assert_eq!(codes, ["E0717"]);
    assert_eq!(fixed, "[project]\nskate = '2.0'\n");
}

/// A 0.1 project read by 0.2 is told what 0.2 changed and what to do
/// about it, not only that the version moved: `[files]` turned strict.
// describes: "tools/skate-toml/project#skate"
#[test]
fn moving_a_project_from_0_1_says_it_needs_a_files_section() {
    // Spelt through `running`, as above.
    let running = "0.2";
    let text = "[project]\nskate = '0.1'\n";
    let mut files = Files::new();
    let file = files.add(FILE_NAME, text);
    let (_, diagnostics) = parse_as(text, file, SkateVersion { major: 0, minor: 2 });
    assert_eq!(diagnostics.len(), 1);
    let refusal = &diagnostics[0];
    assert_eq!(
        refusal.message,
        "this project is written for Skate 0.1, and this is Skate 0.2"
    );
    assert_eq!(
        refusal.notes,
        [
            "Before 1.0, each minor version of Skate may change the language, so a project runs only on the minor version it names.",
            "Skate 0.2 lets a program open only the files `skate.toml` lists under `[files]`, and none when it has no `[files]` section.",
        ]
    );
    let helps: Vec<(&str, bool)> = refusal
        .help
        .iter()
        .map(|h| {
            (
                h.message.as_str(),
                h.applicability == Applicability::Mechanical,
            )
        })
        .collect();
    assert_eq!(
        helps,
        [
            (
                "after moving it, list each file the program opens under `[files]`, such as `write = ['guestbook.sqlite']`: `skate check` names each database file written in the code (E0719), and a path the program builds while it runs is refused when it's opened",
                false,
            ),
            (
                format!("move the project to Skate {running}: `skate = '{running}'`; `skate check` then reports any code that has to change").as_str(),
                true,
            ),
        ]
    );
    // The `[files]` advice is advice: only the version moves.
    assert_eq!(
        read_as(text, running).1,
        format!("[project]\nskate = '{running}'\n")
    );
    // Only the changes a move passes: 0.2's are behind a 0.2 project.
    assert_eq!(
        changes(
            SkateVersion { major: 0, minor: 1 },
            SkateVersion { major: 0, minor: 2 }
        )
        .map(|c| c.version.to_string())
        .collect::<Vec<_>>(),
        ["0.2"]
    );
    assert_eq!(
        changes(
            SkateVersion { major: 0, minor: 2 },
            SkateVersion { major: 0, minor: 3 }
        )
        .count(),
        0
    );
}

#[test]
fn this_skate_is_the_workspace_version() {
    let full = env!("CARGO_PKG_VERSION");
    assert_eq!(read_current_minor().to_string(), skate_version_text(full));
    // Read apart here too, so the test doesn't name the version it runs
    // at: a release moves it, and the suite has to pass on either side.
    let number = |at: usize| full.split('.').nth(at).unwrap().parse().unwrap();
    assert_eq!(
        read_current_minor(),
        SkateVersion {
            major: number(0),
            minor: number(1)
        }
    );
    // The patch is dropped, not the major: 1.4.2 is 1.4.
    assert_eq!(skate_version_text("1.4.2"), "1.4");
}

fn production(config: &Config) -> &Profile {
    config.profile("production").expect("production")
}

fn development(config: &Config) -> &Profile {
    config.profile("development").expect("development")
}

// describes: "tools/skate-toml#profiles", "tools/skate-toml/server", "tools/skate-toml/limits"
#[test]
fn an_empty_file_has_every_default() {
    let (config, problems) = check("");
    assert_eq!(problems, "");
    assert_eq!(config.project.source, "src");
    assert_eq!(config.project.entrypoint, "index.sk8");
    assert_eq!(config.profile_names(), ["development", "production"]);
    let production = production(&config);
    assert_eq!(
        production.server.address,
        Address::Tcp("127.0.0.1:8080".into())
    );
    assert!(production.server.workers.minimum() >= 1);
    assert_eq!(production.server.queue.capacity, 256);
    assert_eq!(production.server.queue.wait, Duration::from_secs(10));
    assert_eq!(
        production.server.connections,
        ConnectionSettings {
            maximum: 1024,
            stall: Duration::from_secs(30)
        }
    );
    assert_eq!(production.server.shutdown_timeout, Duration::from_secs(30));
    assert_eq!(
        production.limits.time,
        Limit::fixed(Duration::from_secs(30))
    );
    assert_eq!(production.limits.memory, Limit::fixed(128 << 20));
    assert_eq!(production.limits.shared, 256 << 20);
    assert_eq!(production.limits.body, 8 << 20);
    assert_eq!(production.limits.bodies, 256 << 20);
    assert_eq!(production.limits.minimum_upload_per_second, 8 << 10);
    assert_eq!(production.timers.maximum, 100_000);
    // decisions: *WebSockets and pub/sub*, 22 and 24.
    assert_eq!(
        production.subscriptions,
        SubscriptionSettings {
            maximum: 10_000,
            message: 64 << 10,
            buffer: 1 << 20,
        }
    );
    // decisions: *WebSockets and pub/sub*, 14.
    assert_eq!(
        production.websockets,
        WebSocketSettings {
            maximum: 1024,
            message: 64 << 10,
            state: 16 << 10,
            buffer: 256 << 10,
            ping: Duration::from_secs(30),
        }
    );
    // decisions: *WebSockets and pub/sub*, 14 and 30.
    assert_eq!(
        production.event_streams,
        EventStreamSettings {
            maximum: 1024,
            buffer: 256 << 10,
            ping: Duration::from_secs(30),
        }
    );
    assert_eq!(
        production.log,
        LogSettings {
            minimum_level: Level::Info,
            requests: false
        }
    );
    assert!(!production.is_development());
}

// describes: "tools/skate-toml#profiles", "tools/skate-toml/log"
#[test]
fn development_differs_from_production_only_in_its_log() {
    let (config, problems) = check("");
    assert_eq!(problems, "");
    let (development, production) = (development(&config), production(&config));
    assert_eq!(
        development.log,
        LogSettings {
            minimum_level: Level::Debug,
            requests: true
        }
    );
    assert_eq!(development.server, production.server);
    assert_eq!(development.limits, production.limits);
    assert_eq!(development.websockets, production.websockets);
    assert_eq!(development.event_streams, production.event_streams);
    assert!(development.is_development());
}

// describes: "tools/skate-toml/server", "tools/skate-toml/limits", "tools/skate-toml/log", "tools/skate-toml/timers"
#[test]
fn settings_are_read() {
    let (config, problems) = check(
        "[project]\nsource = 'app'\n\n[profiles.production.server]\naddress = 'unix:/run/app.sock'\nworkers = { minimum = 2, maximum = 16 }\nqueue = { wait = '500ms' }\n\n[profiles.production.limits]\ntime = '2m'\nmemory = '1GB'\nshared = '3GB'\nbody = '512KB'\n\n[profiles.production.log]\nminimumLevel = 'warning'\nrequests = true\n",
    );
    assert_eq!(problems, "");
    assert_eq!(config.project.source, "app");
    let production = production(&config);
    assert_eq!(
        production.server.address,
        Address::Unix("/run/app.sock".into())
    );
    assert_eq!(
        production.server.workers,
        Workers::Range {
            minimum: 2,
            maximum: 16
        }
    );
    assert_eq!(production.server.queue.capacity, 256);
    assert_eq!(production.server.queue.wait, Duration::from_millis(500));
    assert_eq!(
        production.limits.time,
        Limit::fixed(Duration::from_secs(120))
    );
    assert_eq!(production.limits.memory, Limit::fixed(1 << 30));
    assert_eq!(production.limits.shared, 3 << 30);
    assert_eq!(production.limits.body, 512 << 10);
    assert_eq!(
        production.log,
        LogSettings {
            minimum_level: Level::Warning,
            requests: true
        }
    );
    // The other profile keeps its own defaults: nothing is shared.
    let development = development(&config);
    assert_eq!(
        development.server.address,
        Address::Tcp("127.0.0.1:8080".into())
    );
    assert_eq!(
        development.limits.time,
        Limit::fixed(Duration::from_secs(30))
    );
    assert_eq!(development.limits.shared, 256 << 20);
    assert_eq!(development.log.minimum_level, Level::Debug);
    // Dotted keys under the profile's own heading read the same.
    let (config, problems) = check(
        "[profiles.development]\nserver.workers = 3\nserver.address = '[::1]:0'\nlog.requests = false\n",
    );
    assert_eq!(problems, "");
    let dotted = config.profile("development").unwrap();
    assert_eq!(dotted.server.workers, Workers::Fixed(3));
    assert_eq!(dotted.server.address, Address::Tcp("[::1]:0".into()));
    assert_eq!(
        dotted.log,
        LogSettings {
            minimum_level: Level::Debug,
            requests: false
        }
    );
}

// describes: "tools/skate-toml/limits#time", "tools/skate-toml/limits#memory"
/// `time` and `memory` take one value, which is both what a request
/// starts with and the most it may raise its own to, or a table naming
/// the two; a table missing either, naming another key, or with its
/// `maximum` under its `default`, is refused.
#[test]
fn a_limit_is_one_value_or_a_default_and_a_maximum() {
    let (config, problems) = check(
        "[profiles.production.limits]\ntime = { default = '30s', maximum = '2m' }\nmemory = { default = '128MB', maximum = '512MB' }\n\n[profiles.development.limits]\ntime = '10s'\n",
    );
    assert_eq!(problems, "");
    let live = production(&config);
    assert_eq!(
        live.limits.time,
        Limit {
            default: Duration::from_secs(30),
            maximum: Duration::from_secs(120)
        }
    );
    assert_eq!(
        live.limits.memory,
        Limit {
            default: 128 << 20,
            maximum: 512 << 20
        }
    );
    assert!(!live.limits.time.is_fixed());
    let local = development(&config);
    assert_eq!(local.limits.time, Limit::fixed(Duration::from_secs(10)));
    assert!(local.limits.time.is_fixed());
    // Unwritten, it's the default for both.
    assert_eq!(local.limits.memory, Limit::fixed(128 << 20));

    let (_, problems) =
        check("[profiles.production.limits]\ntime = { default = '2m', maximum = '30s' }\n");
    assert!(
        problems
            .contains("error[E0703]: `time`'s `maximum` ('30s') is less than its `default` ('2m')"),
        "{problems}"
    );
    assert!(
        problems.contains("help: make `maximum` at least `default`, such as `time = { default = '30s', maximum = '2m' }`"),
        "{problems}"
    );
    let (_, problems) = check("[profiles.production.limits]\nmemory = { default = '256MB' }\n");
    assert!(
        problems.contains(
            "error[E0703]: `memory` written as a table needs both `default` and `maximum`"
        ),
        "{problems}"
    );
    assert!(
        problems.contains("Or write one value, `memory = '256MB'`, when no request may raise it"),
        "{problems}"
    );
    let (_, problems) = check(
        "[profiles.production.limits]\ntime = { default = '30s', maximum = '2m', most = '5m' }\n",
    );
    assert!(
        problems.contains("error[E0701]: `[limits.time]` has no setting `most`"),
        "{problems}"
    );
    let (_, problems) =
        check("[profiles.production.limits]\ntime = { default = 30, maximum = '2m' }\n");
    assert!(
        problems.contains("error[E0702]: `default` is a duration in quotes"),
        "{problems}"
    );
    // Equal is allowed, and the same as one value.
    let (config, problems) =
        check("[profiles.production.limits]\ntime = { default = '30s', maximum = '30s' }\n");
    assert_eq!(problems, "");
    assert!(production(&config).limits.time.is_fixed());
}

/// A body is charged to its request before any code could raise the
/// limit, so E0780 holds it to `memory`'s `default`, not its maximum.
#[test]
fn a_body_is_checked_against_the_memory_a_request_starts_with() {
    let (config, problems) = check(
        "[profiles.production.limits]\nmemory = { default = '1MB', maximum = '64MB' }\nbody = '2MB'\n",
    );
    assert_eq!(problems, "");
    let refusals = production(&config).check_serving();
    let headlines: Vec<&str> = refusals.iter().map(|d| d.message.as_str()).collect();
    assert!(
        headlines.contains(
            &"profile `production`'s `limits.body` ('2MB') is more than its `limits.memory`'s `default` ('1MB')"
        ),
        "{headlines:?}"
    );
    let (config, _) = check(
        "[profiles.production.limits]\nmemory = { default = '2MB', maximum = '64MB' }\nbody = '2MB'\n",
    );
    assert!(
        production(&config)
            .check_serving()
            .iter()
            .all(|d| d.code != "E0780"),
    );
}

/// Every setting a declared profile must write, in TOML.
const QA: &str = "[profiles.qa.server]\naddress = '127.0.0.1:9000'\nworkers = 2\nqueue = { capacity = 16, wait = '5s' }\nconnections = { maximum = 64, stall = '7s' }\nshutdownTimeout = '10s'\n\n[profiles.qa.limits]\ntime = '10s'\nmemory = '64MB'\nshared = '96MB'\nbody = '1MB'\nbodies = '20MB'\nminimumUploadPerSecond = '2KB'\n\n[profiles.qa.websockets]\nmaximum = 512\nmessage = '32KB'\nstate = '8KB'\nbuffer = '128KB'\nping = '20s'\n\n[profiles.qa.eventStreams]\nmaximum = 96\nbuffer = '48KB'\nping = '15s'\n\n[profiles.qa.log]\nminimumLevel = 'debug'\nrequests = true\n\n[profiles.qa.timers]\nmaximum = 500\n\n[profiles.qa.subscriptions]\nmaximum = 300\nmessage = '16KB'\nbuffer = '256KB'\n";

#[test]
fn a_declared_profile_that_sets_everything_is_read() {
    let (config, problems) = check(QA);
    assert_eq!(problems, "");
    assert_eq!(config.profile_names(), ["development", "production", "qa"]);
    let qa = config.profile("qa").unwrap();
    assert_eq!(qa.server.address, Address::Tcp("127.0.0.1:9000".into()));
    assert_eq!(qa.server.workers, Workers::Fixed(2));
    assert_eq!(
        qa.server.queue,
        QueueSettings {
            capacity: 16,
            wait: Duration::from_secs(5)
        }
    );
    assert_eq!(
        qa.server.connections,
        ConnectionSettings {
            maximum: 64,
            stall: Duration::from_secs(7)
        }
    );
    assert_eq!(qa.server.shutdown_timeout, Duration::from_secs(10));
    assert_eq!(qa.limits.memory, Limit::fixed(64 << 20));
    assert_eq!(qa.limits.shared, 96 << 20);
    assert_eq!(qa.limits.bodies, 20 << 20);
    assert_eq!(qa.limits.minimum_upload_per_second, 2 << 10);
    assert_eq!(
        qa.websockets,
        WebSocketSettings {
            maximum: 512,
            message: 32 << 10,
            state: 8 << 10,
            buffer: 128 << 10,
            ping: Duration::from_secs(20),
        }
    );
    assert_eq!(
        qa.event_streams,
        EventStreamSettings {
            maximum: 96,
            buffer: 48 << 10,
            ping: Duration::from_secs(15),
        }
    );
    assert_eq!(
        qa.log,
        LogSettings {
            minimum_level: Level::Debug,
            requests: true
        }
    );
    assert_eq!(qa.timers.maximum, 500);
    assert_eq!(
        qa.subscriptions,
        SubscriptionSettings {
            maximum: 300,
            message: 16 << 10,
            buffer: 256 << 10,
        }
    );
    // Only the built-in development profile shows detailed error pages,
    // whatever a declared profile's settings are.
    assert!(!qa.is_development());
}

// describes: "tools/skate-toml#profiles"
#[test]
fn a_declared_profile_must_set_every_setting() {
    let (_, problems) = check("[profiles.qa.server]\nworkers = 2\n");
    assert!(
        problems.contains("error[E0705]: profile `qa` doesn't set 26 settings"),
        "{problems}"
    );
    for line in [
        "server.address = '127.0.0.1:8080'",
        "server.queue.capacity = 256",
        "server.queue.wait = '10s'",
        "server.connections.maximum = 1024",
        "server.connections.stall = '30s'",
        "server.shutdownTimeout = '30s'",
        "limits.time = '30s'",
        "limits.memory = '128MB'",
        "limits.shared = '256MB'",
        "limits.body = '8MB'",
        "limits.bodies = '256MB'",
        "limits.minimumUploadPerSecond = '8KB'",
        "websockets.maximum = 1024",
        "websockets.message = '64KB'",
        "websockets.state = '16KB'",
        "websockets.buffer = '256KB'",
        "websockets.ping = '30s'",
        "eventStreams.maximum = 1024",
        "eventStreams.buffer = '256KB'",
        "eventStreams.ping = '30s'",
        "log.minimumLevel = 'info'",
        "log.requests = false",
        "timers.maximum = 100000",
        "subscriptions.maximum = 10000",
        "subscriptions.message = '64KB'",
        "subscriptions.buffer = '1MB'",
    ] {
        assert!(problems.contains(line), "{line}: {problems}");
    }
    assert!(!problems.contains("server.workers ="), "{problems}");
    // A setting written but wrong is reported for being wrong, not again
    // for being missing.
    let wrong = QA.replace("minimumLevel = 'debug'", "minimumLevel = 'loud'");
    let (_, problems) = check(&wrong);
    assert!(problems.contains("E0703"), "{problems}");
    assert!(!problems.contains("E0705"), "{problems}");
}

/// A setting's old name is refused with its new one, which the safe fix
/// writes, and a declared profile isn't told that it's missing too.
#[test]
fn an_old_setting_name_is_refused_and_the_fix_renames_it() {
    let old = QA
        .replace("minimumLevel", "minimum_level")
        .replace("shutdownTimeout", "shutdown_timeout");
    let file = Files::new().add(FILE_NAME, old.clone());
    let (_, mut diagnostics) = parse_as(&old, file, read_current_minor());
    diagnostics.retain(|d| d.code != "E0718");
    // Last in the file first, so one fix doesn't move the next.
    diagnostics.sort_by_key(|d| std::cmp::Reverse(d.help[0].edits[0].span.start));
    let mut messages: Vec<&str> = diagnostics.iter().map(|d| d.message.as_str()).collect();
    // The order depends on how the TOML library was built.
    messages.sort_unstable();
    assert_eq!(
        messages,
        [
            "the setting `minimum_level` is now `minimumLevel`",
            "the setting `shutdown_timeout` is now `shutdownTimeout`",
        ]
    );
    let mut texts = std::collections::BTreeMap::from([(file, old)]);
    skate_fix_apply(&mut texts, &diagnostics);
    assert_eq!(texts[&file], QA);
}

// describes: "tools/skate-toml#profiles"
#[test]
fn a_built_in_profile_may_set_only_some_settings() {
    for text in [
        "[profiles.production.server]\nworkers = 2\n",
        "[profiles.development.log]\nrequests = false\n",
    ] {
        assert_eq!(check(text).1, "", "{text}");
    }
}

/// `[profiles.<name>.websockets]` (decisions: *WebSockets and pub/sub*,
/// 14): each setting read as written, the rest keeping production's
/// defaults, and the other profile keeping its own.
// describes: "tools/skate-toml/websockets"
#[test]
fn websocket_settings_are_read() {
    let (config, problems) = check(
        "[profiles.production.websockets]\nmaximum = 20000\nmessage = '1MB'\nstate = '2KB'\nbuffer = '1536KB'\nping = '45s'\n",
    );
    assert_eq!(problems, "");
    assert_eq!(
        production(&config).websockets,
        WebSocketSettings {
            maximum: 20_000,
            message: 1 << 20,
            state: 2 << 10,
            buffer: 1536 << 10,
            ping: Duration::from_secs(45),
        }
    );
    assert_eq!(development(&config).websockets.maximum, 1024);
    let (config, problems) = check("[profiles.production.websockets]\nping = '1m30s'\n");
    assert_eq!(problems, "");
    let websockets = production(&config).websockets;
    assert_eq!(websockets.ping, Duration::from_secs(90));
    assert_eq!(
        (websockets.maximum, websockets.message, websockets.buffer),
        (1024, 64 << 10, 256 << 10)
    );
}

/// `[project] buildSize`: 256 MB unless written, read as a size, and
/// refused past 4 GB, the ceiling every reader of a `.sk8r` keeps, with
/// the default kept. 4 GB itself is allowed and one kilobyte more isn't.
// describes: "tools/skate-toml/project#buildSize"
#[test]
fn build_size_is_read_and_refused_past_the_ceiling() {
    let (config, problems) = check("");
    assert_eq!(problems, "");
    assert_eq!(config.project.build_size, 256 << 20);
    assert_eq!(DEFAULT_BUILD_SIZE, 256 << 20);
    assert_eq!(
        schema::BUILD_SIZE.default,
        Some(format!("'{}'", show_size(DEFAULT_BUILD_SIZE)).as_str())
    );
    let (config, problems) = check("[project]\nbuildSize = '1GB'\n");
    assert_eq!(problems, "");
    assert_eq!(config.project.build_size, 1 << 30);
    let (config, problems) = check("[project]\nbuildSize = '4GB'\n");
    assert_eq!(problems, "");
    assert_eq!(config.project.build_size, 4 << 30);

    let (config, problems) = check("[project]\nbuildSize = '4194305KB'\n");
    assert_eq!(
        problems,
        "error[E0703]: `buildSize` can be at most `'4GB'`, and this is `'4194305KB'`
  ╭▸ skate.toml:2:13
  │
2 │ buildSize = '4194305KB'
  │             ━━━━━━━━━━━ the value of `buildSize`
  │
  ╰ help: write `buildSize = '4GB'` or less, and keep files larger than that on the disk, listed under `[files] read`, rather than embedding them

"
    );
    assert_eq!(config.project.build_size, 256 << 20);

    for (case, headline) in [
        (
            "buildSize = '0MB'",
            "error[E0703]: a size must be more than zero",
        ),
        (
            "buildSize = '1TB'",
            "error[E0703]: `TB` isn't a unit of size",
        ),
        (
            "buildSize = 1073741824",
            "error[E0702]: `buildSize` is a size in quotes, such as `'128MB'`",
        ),
    ] {
        let (config, problems) = check(&format!("[project]\n{case}\n"));
        assert_eq!(problems.lines().next(), Some(headline), "{case}");
        assert_eq!(config.project.build_size, 256 << 20, "{case}");
    }
}

/// Each `[websockets]` setting's wrong values, with the diagnostic a
/// reader gets: the wrong type (E0702), a value that can't be right
/// (E0703), and a misspelt name (E0701).
// describes: "tools/skate-toml/websockets"
#[test]
fn a_websocket_setting_that_cant_be_right_is_refused() {
    let at = "[profiles.production.websockets]\n";
    let (config, problems) = check(&format!("{at}maximum = 0\n"));
    assert_eq!(
        problems,
        "error[E0703]: this must be a whole number of at least 1
  ╭▸ skate.toml:2:11
  │
2 │ maximum = 0
  │           ━ the value of `maximum`
  │
  ╰ help: write a positive whole number

"
    );
    // A setting with a mistake keeps its default.
    assert_eq!(production(&config).websockets.maximum, 1024);
    let (_, problems) = check(&format!("{at}message = 65536\n"));
    assert_eq!(
        problems,
        "error[E0702]: `message` is a size in quotes, such as `'128MB'`
  ╭▸ skate.toml:2:11
  │
2 │ message = 65536
  │           ━━━━━ this is a whole number
  │
  ├ note: Durations and sizes are text with a unit (`'30s'`, `'128MB'`), so the unit is always written.
  ╰ help: `skate explain config` shows every setting with its default

"
    );
    for (case, headline) in [
        (
            "buffer = '0KB'",
            "error[E0703]: a size must be more than zero",
        ),
        (
            "state = '16 KB'",
            "error[E0703]: ` KB` isn't a unit of size",
        ),
        (
            "ping = '0s'",
            "error[E0703]: `0s` is too short: a duration must be more than zero",
        ),
        (
            "ping = 30",
            "error[E0702]: `ping` is a duration in quotes, such as `'30s'`",
        ),
    ] {
        let (_, problems) = check(&format!("{at}{case}\n"));
        assert_eq!(problems.lines().next(), Some(headline), "{case}");
    }
    let (_, problems) = check(&format!("{at}maximumm = 10\n"));
    assert_eq!(
        problems,
        "error[E0701]: `[profiles.production.websockets]` has no setting `maximumm`
  ╭▸ skate.toml:2:1
  │
2 │ maximumm = 10
  │ ━━━━━━━━ unknown setting
  │
  ╰ note: The settings in `[profiles.production.websockets]` are `maximum`, `message`, `state`, `buffer`, `ping`.
help: did you mean `maximum`?
  ╭╴
2 - maximumm = 10
2 + maximum = 10
  ╰╴

"
    );
}

/// `[profiles.<name>.subscriptions]` (decisions: *WebSockets and
/// pub/sub*, 22 and 24): each setting read as written, the rest keeping
/// production's defaults, and a value that can't be right refused.
// describes: "tools/skate-toml/subscriptions"
#[test]
fn subscription_settings_are_read() {
    let (config, problems) =
        check("[profiles.production.subscriptions]\nmaximum = 50\nbuffer = '4KB'\n");
    assert_eq!(problems, "");
    assert_eq!(
        production(&config).subscriptions,
        SubscriptionSettings {
            maximum: 50,
            message: 64 << 10,
            buffer: 4 << 10,
        }
    );
    assert_eq!(development(&config).subscriptions.maximum, 10_000);
    let (_, problems) = check("[profiles.production.subscriptions]\nmessage = 65536\n");
    assert_eq!(
        problems.lines().next(),
        Some("error[E0702]: `message` is a size in quotes, such as `'128MB'`")
    );
    let (_, problems) = check("[profiles.production.subscriptions]\nmaximum = 0\n");
    assert_eq!(
        problems.lines().next(),
        Some("error[E0703]: this must be a whole number of at least 1")
    );
}

/// `[profiles.<name>.eventStreams]` (decisions: *WebSockets and
/// pub/sub*, 14 and 30): each setting read as written, the rest keeping
/// production's defaults, the other profile its own, and a value that
/// can't be right refused. It has no `state` or `message`: a stream's
/// state is held to `websockets.state`, and nothing comes in.
// describes: "tools/skate-toml/event-streams"
#[test]
fn event_stream_settings_are_read() {
    let (config, problems) =
        check("[profiles.production.eventStreams]\nmaximum = 5000\nping = '15s'\n");
    assert_eq!(problems, "");
    assert_eq!(
        production(&config).event_streams,
        EventStreamSettings {
            maximum: 5000,
            buffer: 256 << 10,
            ping: Duration::from_secs(15),
        }
    );
    assert_eq!(development(&config).event_streams.maximum, 1024);
    let (config, problems) = check("[profiles.production.eventStreams]\nbuffer = '1MB'\n");
    assert_eq!(problems, "");
    assert_eq!(production(&config).event_streams.buffer, 1 << 20);
    let (_, problems) = check("[profiles.production.eventStreams]\nbuffer = 65536\n");
    assert_eq!(
        problems.lines().next(),
        Some("error[E0702]: `buffer` is a size in quotes, such as `'128MB'`")
    );
    let (_, problems) = check("[profiles.production.eventStreams]\nmaximum = 0\n");
    assert_eq!(
        problems.lines().next(),
        Some("error[E0703]: this must be a whole number of at least 1")
    );
    let (_, problems) = check("[profiles.production.eventStreams]\nstate = '16KB'\n");
    assert!(
        problems.contains(
            "note: The settings in `[profiles.production.eventStreams]` are `maximum`, `buffer`, `ping`."
        ),
        "{problems}"
    );
}

#[test]
fn mistakes() {
    let cases = [
        "[project\n",
        "[projet]\n",
        "[profiles.production.server]\nadress = '127.0.0.1:80'\n",
        "[profiles.production.server]\nqueue = { capacty = 10 }\n",
        "[profiles.production.limits]\ntime = 30\n",
        "[profiles.production.limits]\nmemory = '128 MB'\n",
        "[profiles.production.limits]\nshared = 256\n",
        "[profiles.production.limits]\nshared = '1TB'\n",
        "[profiles.production.limits]\nshard = '256MB'\n",
        "[profiles.production.limits]\ntime = '30sec'\n",
        "[profiles.production.limits]\nbody = '0B'\n",
        "[profiles.production.server]\naddress = 'localhost'\n",
        "[profiles.production.server]\naddress = '::1:80'\n",
        "[profiles.production.server]\nworkers = 0\n",
        "[profiles.production.server]\nworkers = { minimum = 8, maximum = 2 }\n",
        "[profiles.production.server]\nworkers = { minimum = 2 }\n",
        "[profiles.production.sever]\n",
        "[profiles.production.log]\nminimumLevel = 'warn'\n",
        "[profiles.production.log]\nminimum_level = 'info'\n",
        "[profiles.production.log]\nrequests = 'yes'\n",
        "[profiles.prodution.server]\nworkers = 2\n",
        "profiles = 1\n",
        "[project]\nsource = ''\n",
        "[server]\naddress = '0.0.0.0:80'\n",
        "[profiles.production]\nparameters = 'live'\n",
        "[profiles.production.parameters]\nlaunch = 2026-11-10T09:00:00\n",
        "[profiles.production.parameters]\nratio = inf\n",
        "[profiles.production.parameters]\ndatabase = 'postgres://app:hunter2@db/app'\n",
    ];
    let mut out = String::new();
    for case in cases {
        out.push_str(&format!("=== {case}{}\n", check(case).1));
    }
    insta::assert_snapshot!(out);
}

#[test]
fn the_example_is_a_valid_file_of_defaults() {
    let text = example();
    let uncommented: String = text
        .lines()
        .map(|line| match line.strip_prefix("# ") {
            // `scheme` has no default, so its line is an example, which
            // needs `trustedProxies`: `forwardedHeader`'s is left as it
            // is by its name, and `scheme`'s by this.
            Some(rest) if rest_is_setting(line) && !rest.starts_with("scheme = ") => {
                rest.to_string()
            }
            _ => line.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n");
    let (config, problems) = check(&uncommented);
    assert_eq!(problems, "", "{uncommented}");
    let (defaults, _) = check("");
    // The same settings; only the example says where `skate` and
    // `source` are written.
    assert!(config.project.skate_at.is_some());
    assert_eq!(
        crate::ProjectSettings {
            skate_at: None,
            source_at: None,
            ..config.project.clone()
        },
        defaults.project
    );
    for name in ["development", "production"] {
        let (written, default) = (
            config.profile(name).unwrap(),
            defaults.profile(name).unwrap(),
        );
        assert_eq!(written.limits, default.limits, "{name}");
        assert_eq!(written.websockets, default.websockets, "{name}");
        assert_eq!(written.event_streams, default.event_streams, "{name}");
        assert_eq!(written.server.queue, default.server.queue, "{name}");
        assert_eq!(written.log, default.log, "{name}");
    }
    // The running version, which `make release` moves, as a
    // placeholder: the snapshot shows where it goes, and stays put.
    let skate = format!("skate = '{}'", read_current_minor());
    assert!(text.contains(&skate), "{text}");
    insta::assert_snapshot!(text.replace(&skate, "skate = '<current minor>'"));
}

/// A commented-out setting line: `# name = value`.
fn rest_is_setting(line: &str) -> bool {
    line.strip_prefix("# ").is_some_and(|rest| {
        rest.split_once(" = ")
            .is_some_and(|(name, _)| name.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
    })
}

/// The values as the program will read them, with where each is.
fn parameters(text: &str) -> (Vec<(String, ParameterKind)>, String) {
    let (config, problems) = check(text);
    let entries = production(&config)
        .parameters
        .entries
        .iter()
        .map(|entry| (entry.key.clone(), entry.value.kind.clone()))
        .collect();
    (entries, problems)
}

fn number(text: &str) -> ParameterKind {
    ParameterKind::Number(text.to_string())
}

/// TOML spells a whole number several ways; the program gets one, in
/// decimal, so `0x1F` isn't read as the text `1F` and `1_000` isn't read
/// as `1`. A fraction keeps its digits.
// describes: "tools/skate-toml/parameters"
#[test]
fn parameters_keep_toml_values_in_order() {
    let (entries, problems) = parameters(
        "[profiles.production.parameters]\nhex = 0x1F\nbig = 1_000\nnegative = -7\nplus = +3\nfraction = 0.25\nexponent = 1e3\non = false\nname = 'shop'\nlist = [1, 'a']\nmail = { from = 'x' }\n",
    );
    assert_eq!(problems, "");
    let keys: Vec<&str> = entries.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(
        keys,
        [
            "hex", "big", "negative", "plus", "fraction", "exponent", "on", "name", "list", "mail"
        ]
    );
    let value = |key: &str| entries.iter().find(|(k, _)| k == key).unwrap().1.clone();
    assert_eq!(value("hex"), number("31"));
    assert_eq!(value("big"), number("1000"));
    assert_eq!(value("negative"), number("-7"));
    assert_eq!(value("plus"), number("3"));
    assert_eq!(value("fraction"), number("0.25"));
    assert_eq!(value("exponent"), number("1e3"));
    assert_eq!(value("on"), ParameterKind::Boolean(false));
    assert_eq!(value("name"), ParameterKind::String("shop".into()));
    let ParameterKind::Array(items) = value("list") else {
        panic!("an array");
    };
    let items: Vec<ParameterKind> = items.into_iter().map(|item| item.kind).collect();
    assert_eq!(items, [number("1"), ParameterKind::String("a".into())]);
    let ParameterKind::Table(mail) = value("mail") else {
        panic!("a table");
    };
    assert_eq!(mail.entries[0].key, "from");
}

/// Each profile has its own table, and one that writes none has an empty
/// one with nowhere to point: the built-in profiles exist unwritten.
// describes: "tools/skate-toml/parameters"
#[test]
fn each_profile_has_its_own_parameters() {
    let (config, problems) = check("[profiles.development.parameters]\npayments = 'sandbox'\n");
    assert_eq!(problems, "");
    let development = &development(&config).parameters;
    assert_eq!(development.entries.len(), 1);
    assert!(development.at.is_some());
    assert_eq!(production(&config).parameters, Parameters::default());
}

/// Only a URL's password is refused: an empty one, a user with no
/// password, and text with a colon and an `@` that isn't a URL all pass,
/// so the check tells a credential from its nearest harmless shapes.
#[test]
fn only_a_url_with_a_password_is_refused() {
    for harmless in [
        "'postgres://app@db/app'",
        "'postgres://app:@db/app'",
        "'mailto:ops@example.com'",
        "'note: write to ops@example.com'",
        "'https://example.com/a:b@c'",
    ] {
        let (_, problems) = parameters(&format!(
            "[profiles.production.parameters]\nx = {harmless}\n"
        ));
        assert_eq!(problems, "", "{harmless}");
    }
    let (entries, problems) =
        parameters("[profiles.production.parameters]\nx = 'redis://:secret@cache:6379'\n");
    assert!(problems.contains("error[E0707]"), "{problems}");
    assert!(entries.is_empty());
}

/// Written back as the file would write them, in the largest whole unit,
/// so `1500ms` isn't rounded to `1s` and `1536KB` isn't `1MB`.
#[test]
fn durations_and_sizes_are_shown_as_written() {
    assert_eq!(show_duration(Duration::from_secs(30)), "30s");
    assert_eq!(show_duration(Duration::from_millis(1500)), "1500ms");
    assert_eq!(show_duration(Duration::from_secs(120)), "2m");
    assert_eq!(show_duration(Duration::from_secs(7200)), "2h");
    assert_eq!(show_duration(Duration::ZERO), "0ms");
    assert_eq!(show_size(8 << 20), "8MB");
    assert_eq!(show_size(1536 << 10), "1536KB");
    assert_eq!(show_size(10), "10B");
    assert_eq!(show_size(1 << 30), "1GB");
    // Each round-trips through the parser.
    assert_eq!(
        duration(&show_duration(Duration::from_millis(1500))),
        Ok(Duration::from_millis(1500))
    );
    assert_eq!(parse_size(&show_size(1536 << 10)), Ok(1536 << 10));
}

fn destinations(profile: &Profile) -> Vec<String> {
    profile.destinations.iter().map(Destination::text).collect()
}

/// `[network] destinations` is every profile's, and a profile's own list
/// adds to it; with none, nothing may be reached. The witnesses: the
/// development profile's mock isn't production's, a scheme's own port is
/// left out of the text, and a declared profile needn't write any.
// describes: "tools/skate-toml/network#destinations"
#[test]
fn destinations_are_listed_once_and_added_to_by_a_profile() {
    let (empty, problems) = check("");
    assert_eq!(problems, "");
    assert!(production(&empty).destinations.is_empty());
    let (config, problems) = check(
        "[network]\ndestinations = ['https://api.stripe.com', 'HTTPS://*.AmazonAWS.com', 'https://api.example.com:8443']\n\n[profiles.development.network]\ndestinations = ['http://localhost:4010']\n\n[profiles.qa.server]\naddress = '127.0.0.1:9000'\nworkers = 2\nqueue = { capacity = 8, wait = '5s' }\nconnections = { maximum = 64, stall = '30s' }\nshutdownTimeout = '5s'\n[profiles.qa.limits]\ntime = '5s'\nmemory = '64MB'\nshared = '96MB'\nbody = '1MB'\nbodies = '256MB'\nminimumUploadPerSecond = '8KB'\n[profiles.qa.websockets]\nmaximum = 16\nmessage = '4KB'\nstate = '1KB'\nbuffer = '16KB'\nping = '5s'\n[profiles.qa.eventStreams]\nmaximum = 64\nbuffer = '64KB'\nping = '30s'\n\n[profiles.qa.log]\nminimumLevel = 'info'\nrequests = false\n[profiles.qa.timers]\nmaximum = 100000\n[profiles.qa.subscriptions]\nmaximum = 10000\nmessage = '64KB'\nbuffer = '1MB'\n",
    );
    assert_eq!(problems, "");
    assert_eq!(
        destinations(production(&config)),
        [
            "https://api.stripe.com",
            "https://*.amazonaws.com",
            "https://api.example.com:8443"
        ]
    );
    assert_eq!(
        destinations(development(&config)),
        [
            "https://api.stripe.com",
            "https://*.amazonaws.com",
            "https://api.example.com:8443",
            "http://localhost:4010"
        ]
    );
    assert_eq!(destinations(config.profile("qa").unwrap()).len(), 3);
}

/// What an entry allows: its scheme and port exactly, a `*.` only the
/// subdomains (not the parent itself), `https://*` any host by name.
// describes: "tools/skate-toml/network#destinations"
#[test]
fn a_destination_allows_its_scheme_host_and_port() {
    let (config, problems) = check(
        "[network]\ndestinations = ['https://api.stripe.com', 'https://*.amazonaws.com', 'http://localhost:4010', 'https://*', 'postgres://db.internal', 'postgresql://reports.internal:6432']\n",
    );
    assert_eq!(problems, "");
    let list = &production(&config).destinations;
    assert!(list[0].allows("https", "API.Stripe.com", 443));
    assert!(!list[0].allows("http", "api.stripe.com", 80));
    assert!(!list[0].allows("https", "api.stripe.com", 8443));
    assert!(list[1].allows("https", "s3.amazonaws.com", 443));
    assert!(!list[1].allows("https", "amazonaws.com", 443));
    assert!(!list[1].allows("https", "evilamazonaws.com", 443));
    assert!(list[2].allows("http", "localhost", 4010));
    assert!(!list[2].allows("http", "localhost", 4011));
    assert!(list[3].is_any() && list[3].allows("https", "anything.example", 443));
    // A database host: `postgresql` is `postgres`, and its own port is
    // 5432, so another port isn't it.
    assert!(list[4].allows("postgres", "db.internal", 5432));
    assert!(!list[4].allows("postgres", "db.internal", 5433));
    assert!(!list[4].allows("https", "db.internal", 443));
    assert_eq!(list[4].text(), "postgres://db.internal");
    assert!(list[5].allows("postgres", "reports.internal", 6432));
    assert_eq!(list[5].text(), "postgres://reports.internal:6432");
}

/// A Redis server is listed by its scheme, and the scheme is part of the
/// entry: plain text and TLS are two destinations even on one host and
/// port, so listing one never allows the other. Both default to 6379.
// describes: "tools/skate-toml/network#destinations"
#[test]
fn a_redis_destination_names_plain_text_or_tls() {
    assert_eq!(crate::default_port("redis"), 6379);
    assert_eq!(crate::default_port("rediss"), 6379);
    let (config, problems) = check(
        "[network]\ndestinations = ['redis://cache.internal', 'rediss://cache.example.com:6380']\n",
    );
    assert_eq!(problems, "");
    let list = &production(&config).destinations;
    assert!(list[0].allows("redis", "cache.internal", 6379));
    assert!(!list[0].allows("rediss", "cache.internal", 6379));
    assert!(!list[0].allows("redis", "cache.internal", 6380));
    assert_eq!(list[0].text(), "redis://cache.internal");
    assert!(list[1].allows("rediss", "cache.example.com", 6380));
    assert!(!list[1].allows("redis", "cache.example.com", 6380));
    assert_eq!(list[1].text(), "rediss://cache.example.com:6380");
    // A browser is never on a Redis server.
    let (_, problems) = check("[http]\ntrustedOrigins = ['redis://cache.internal']\n");
    assert!(
        problems.contains("isn't a site a browser can be on"),
        "{problems}"
    );
}

/// Each malformed entry is reported, with the form to write.
// describes: "tools/skate-toml/network#destinations"
#[test]
fn a_destination_with_a_path_or_a_bare_star_is_refused() {
    for (entry, says) in [
        ("https://api.stripe.com/v1", "no path, query, or user name"),
        (
            "ftp://example.com",
            "`ftp` isn't `https`, `http`, `postgres`, `redis`, or `rediss`",
        ),
        ("http://*", "`*` is allowed only as `https://*`"),
        ("https://api.*.com", "a `*` may only start it"),
        ("https://example.com:080", "isn't a port"),
        ("api.stripe.com", "has no scheme"),
    ] {
        let (_, problems) = check(&format!("[network]\ndestinations = ['{entry}']\n"));
        assert!(problems.contains(says), "{entry}: {problems}");
    }
}

/// `[http] trustedOrigins` is every profile's, a profile's own adding to
/// it, each written back as a browser sends `Origin`: the scheme's own
/// port left out, the host lowercase.
// describes: "tools/skate-toml/http#trustedOrigins"
#[test]
fn trusted_origins_are_listed_once_and_added_to_by_a_profile() {
    let (empty, problems) = check("");
    assert_eq!(problems, "");
    assert!(production(&empty).trusted_origins.is_empty());
    let (config, problems) = check(
        "[http]\ntrustedOrigins = ['HTTPS://Admin.example.com:443', 'https://shop.example.com:8443']\n\n[profiles.development.http]\ntrustedOrigins = ['http://localhost:5173']\n",
    );
    assert_eq!(problems, "");
    let texts = |profile: &Profile| -> Vec<String> {
        profile
            .trusted_origins
            .iter()
            .map(Destination::text)
            .collect()
    };
    assert_eq!(
        texts(production(&config)),
        ["https://admin.example.com", "https://shop.example.com:8443"]
    );
    assert_eq!(
        texts(development(&config)),
        [
            "https://admin.example.com",
            "https://shop.example.com:8443",
            "http://localhost:5173"
        ]
    );
    // Destinations and trusted origins are separate lists.
    assert!(development(&config).destinations.is_empty());
}

/// `[html] resourceOrigins` is every profile's, a profile's own adding
/// to it, as `trustedOrigins` is; each is an `https` origin, written
/// back with the scheme's own port left out and the host lowercase.
// describes: "tools/skate-toml/html#resourceOrigins"
#[test]
fn resource_origins_are_https_and_added_to_by_a_profile() {
    let (empty, problems) = check("");
    assert_eq!(problems, "");
    assert!(production(&empty).resource_origins.is_empty());
    let (config, problems) = check(
        "[html]\nresourceOrigins = ['HTTPS://CDN.example.com:443']\n\n[profiles.development.html]\nresourceOrigins = ['https://localhost:5173']\n",
    );
    assert_eq!(problems, "");
    let texts = |profile: &Profile| -> Vec<String> {
        profile
            .resource_origins
            .iter()
            .map(Destination::text)
            .collect()
    };
    assert_eq!(texts(production(&config)), ["https://cdn.example.com"]);
    assert_eq!(
        texts(development(&config)),
        ["https://cdn.example.com", "https://localhost:5173"]
    );
    // Trusted origins and resource origins are separate lists.
    assert!(development(&config).trusted_origins.is_empty());
    for (entry, says, fix) in [
        (
            "http://cdn.example.com",
            "isn't `https`",
            "'https://cdn.example.com'",
        ),
        (
            "http://localhost:5173",
            "isn't `https`",
            "'https://localhost:5173'",
        ),
        (
            "https://*.example.com",
            "names more than one site",
            "'https://admin.example.com'",
        ),
        (
            "https://cdn.example.com/js/",
            "no path, query, or user name",
            "'https://admin.example.com'",
        ),
    ] {
        let (_, problems) = check(&format!(
            "[profiles.production.html]\nresourceOrigins = ['{entry}']\n"
        ));
        assert!(problems.contains(says), "{entry}: {problems}");
        assert!(problems.contains(fix), "{entry}: {problems}");
    }
}

/// A trusted origin is one site: a wildcard, a path or a missing scheme
/// is refused with the form to write.
// describes: "tools/skate-toml/http#trustedOrigins"
#[test]
fn a_trusted_origin_with_a_wildcard_or_a_path_is_refused() {
    for (entry, says) in [
        ("https://*.example.com", "names more than one site"),
        ("https://*", "names more than one site"),
        ("https://admin.example.com/", "no path, query, or user name"),
        ("admin.example.com", "has no scheme"),
        (
            "postgres://admin.example.com",
            "a browser's origin is `https://` or `http://`",
        ),
    ] {
        let (_, problems) = check(&format!("[http]\ntrustedOrigins = ['{entry}']\n"));
        assert!(problems.contains(says), "{entry}: {problems}");
        assert!(
            problems.contains("https://admin.example.com'`"),
            "{entry}: {problems}"
        );
    }
    let (_, problems) = check("[http]\ntrustedOrigins = [5]\n");
    assert!(problems.contains("an origin in quotes"), "{problems}");
}

/// `[http] hosts` is every profile's, a profile's own adding to it,
/// lowercase. Production lists none unless the file does, a declared
/// profile needn't write any (`skate serve` refuses an empty list), and
/// `development` lists the names a server on this machine is reached by
/// until it writes its own, which replace them.
// describes: "tools/skate-toml/http#hosts"
#[test]
fn hosts_are_listed_once_and_added_to_by_a_profile() {
    let (empty, problems) = check("");
    assert_eq!(problems, "");
    assert!(production(&empty).hosts.is_empty());
    assert_eq!(
        development(&empty).hosts,
        ["localhost", "127.0.0.1", "[::1]"]
    );
    let (config, problems) = check(&format!(
        "[http]\nhosts = ['Example.com', '*.example.com']\n\n[profiles.development.http]\nhosts = ['app.test', 'example.com']\n\n[profiles.qa.http]\nhosts = ['[::1]']\n\n{QA}"
    ));
    assert_eq!(problems, "");
    assert_eq!(production(&config).hosts, ["example.com", "*.example.com"]);
    assert_eq!(
        development(&config).hosts,
        ["example.com", "*.example.com", "app.test"]
    );
    assert_eq!(
        config.profile("qa").unwrap().hosts,
        ["example.com", "*.example.com", "[::1]"]
    );
}

/// A listed name matches itself in any case; `*.example.com` matches a
/// subdomain at any depth and never the name itself, nor a name that
/// only ends the same way.
// describes: "tools/skate-toml/http#hosts"
#[test]
fn a_host_matches_its_entry_or_a_subdomain_of_a_wildcard() {
    let hosts = ["example.com".to_string(), "*.shop.test".to_string()];
    for (host, matches) in [
        ("example.com", true),
        ("EXAMPLE.com", true),
        ("www.example.com", false),
        ("example.co", false),
        ("a.shop.test", true),
        ("a.b.shop.test", true),
        ("shop.test", false),
        ("evilshop.test", false),
        (".shop.test", false),
    ] {
        assert_eq!(match_host(&hosts, host), matches, "{host}");
    }
}

/// A host is listed as `Host` names it, without a scheme, a port or a
/// path, and a `*` only as a leading `*.`: anything else is refused
/// with the entry to write.
// describes: "tools/skate-toml/http#hosts"
#[test]
fn a_host_with_a_scheme_a_port_or_a_misplaced_wildcard_is_refused() {
    for (entry, says, fix) in [
        ("https://example.com", "has a scheme", "`'example.com'`"),
        ("example.com:8080", "has a port", "`'example.com'`"),
        ("[::1]:8080", "has a port", "`'[::1]'`"),
        ("example.com/admin", "a host has no path", "`'example.com'`"),
        (
            "www.*.example.com",
            "a `*` may only start one",
            "`'*.example.com'`",
        ),
        ("*", "a `*` may only start one", "`'*.example.com'`"),
        ("", "names no host", "`'example.com'`"),
        ("[nope]", "isn't an IPv6 address", "`'[::1]'`"),
    ] {
        let (_, problems) = check(&format!("[http]\nhosts = ['{entry}']\n"));
        assert!(problems.contains("E0703"), "{entry}: {problems}");
        assert!(problems.contains(says), "{entry}: {problems}");
        assert!(problems.contains(fix), "{entry}: {problems}");
    }
    let (_, problems) = check("[http]\nhosts = [5]\n");
    assert!(problems.contains("a host name in quotes"), "{problems}");
}

/// `workingDirectory` is a profile's own, outside any section, and
/// optional even in a declared profile: unset, relative paths start
/// from the folder holding `skate.toml` (or the `.sk8r`); relative, from
/// that folder; absolute, from itself.
// describes: "tools/skate-toml/profiles#workingDirectory"
#[test]
fn working_directory_is_optional_and_resolved_from_the_default() {
    let base = Path::new("/srv/guestbook");
    let (empty, problems) = check("");
    assert_eq!(problems, "");
    assert_eq!(production(&empty).working_directory, None);
    assert_eq!(
        production(&empty).working_directory(base),
        PathBuf::from("/srv/guestbook")
    );
    let (config, problems) = check(
        "[profiles.production]\nworkingDirectory = '/var/lib/guestbook'\n\n[profiles.development]\nworkingDirectory = 'data'\n",
    );
    assert_eq!(problems, "");
    assert_eq!(
        production(&config).working_directory(base),
        PathBuf::from("/var/lib/guestbook")
    );
    assert_eq!(
        development(&config).working_directory(base),
        PathBuf::from("/srv/guestbook/data")
    );
    // A bare `skate.toml`'s folder is the empty path: the current
    // directory, never a working directory with no name.
    let here = std::env::current_dir().expect("a current directory");
    assert_eq!(production(&empty).working_directory(Path::new("")), here);
    assert_eq!(
        development(&config).working_directory(Path::new("")),
        here.join("data")
    );
    assert_eq!(
        production(&empty).usable_working_directory(Path::new("")),
        Ok(here)
    );
    // A declared profile isn't told it left it out.
    let (_, problems) = check(&format!(
        "[profiles.qa]\nworkingDirectory = 'qa'\n{DECLARED_QA_SECTIONS}"
    ));
    assert_eq!(problems, "");
}

/// Every setting of a declared profile but `workingDirectory`, so a test
/// of that one isn't also told what it left out.
const DECLARED_QA_SECTIONS: &str = "\n[profiles.qa.server]\naddress = '127.0.0.1:9000'\nworkers = 2\nqueue = { capacity = 8, wait = '1s' }\nconnections = { maximum = 64, stall = '30s' }\nshutdownTimeout = '1s'\n\n[profiles.qa.limits]\ntime = '1s'\nmemory = '8MB'\nshared = '64MB'\nbody = '1MB'\nbodies = '256MB'\nminimumUploadPerSecond = '8KB'\n\n[profiles.qa.websockets]\nmaximum = 64\nmessage = '4KB'\nstate = '1KB'\nbuffer = '16KB'\nping = '5s'\n\n[profiles.qa.eventStreams]\nmaximum = 64\nbuffer = '64KB'\nping = '30s'\n\n[profiles.qa.log]\nminimumLevel = 'info'\nrequests = false\n[profiles.qa.timers]\nmaximum = 100000\n[profiles.qa.subscriptions]\nmaximum = 10000\nmessage = '64KB'\nbuffer = '1MB'\n";

/// A `workingDirectory` that can't be one is refused with what to write:
/// empty, `~` (never expanded) or not text.
// describes: "tools/skate-toml/profiles#workingDirectory"
#[test]
fn a_working_directory_that_cant_be_one_is_refused() {
    for (value, says) in [
        ("''", "a folder can't be empty"),
        ("'~/guestbook'", "isn't expanded to a home folder"),
        ("5", "a folder in quotes"),
    ] {
        let (_, problems) = check(&format!(
            "[profiles.production]\nworkingDirectory = {value}\n"
        ));
        assert!(problems.contains(says), "{value}: {problems}");
    }
    // A misspelling is an unknown name with the right one offered.
    let (_, problems) = check("[profiles.production]\nworkDirectory = 'data'\n");
    assert!(problems.contains("workingDirectory"), "{problems}");
}

/// `[daemon]` (decisions: *Daemon mode and server control*): two files,
/// each optional, in every profile, a declared one too, resolved from the
/// working directory. The witnesses: production's files aren't
/// development's, and a relative file lands under `workingDirectory`, not
/// beside `skate.toml`.
// describes: "tools/skate-toml/daemon"
#[test]
fn daemon_files_are_optional_and_resolved_from_the_working_directory() {
    let base = Path::new("/srv/guestbook");
    let (empty, problems) = check("");
    assert_eq!(problems, "");
    assert_eq!(production(&empty).daemon, DaemonSettings::default());
    let (config, problems) = check(
        "[profiles.production]\nworkingDirectory = '/var/lib/guestbook'\n\n[profiles.production.daemon]\npidFile = 'run/guestbook.pid'\nlogFile = '/var/log/guestbook.log'\n\n[profiles.development.daemon]\npidFile = 'dev.pid'\n",
    );
    assert_eq!(problems, "");
    let daemon = &production(&config).daemon;
    assert_eq!(daemon.pid_file.as_deref(), Some("run/guestbook.pid"));
    assert_eq!(daemon.log_file.as_deref(), Some("/var/log/guestbook.log"));
    assert_eq!(
        production(&config).daemon_file("run/guestbook.pid", base),
        PathBuf::from("/var/lib/guestbook/run/guestbook.pid")
    );
    assert_eq!(
        production(&config).daemon_file("/var/log/guestbook.log", base),
        PathBuf::from("/var/log/guestbook.log")
    );
    assert_eq!(
        development(&config).daemon,
        DaemonSettings {
            pid_file: Some("dev.pid".into()),
            log_file: None,
            rotation: None,
        }
    );
    assert_eq!(
        development(&config).daemon_file("dev.pid", base),
        PathBuf::from("/srv/guestbook/dev.pid")
    );
    // A declared profile isn't told it left `[daemon]` out, and may
    // write it.
    let (_, problems) = check(DECLARED_QA_SECTIONS);
    assert_eq!(problems, "");
    let (config, problems) = check(&format!(
        "[profiles.qa.daemon]\npidFile = 'qa.pid'\n{DECLARED_QA_SECTIONS}"
    ));
    assert_eq!(problems, "");
    assert_eq!(
        config.profile("qa").unwrap().daemon.pid_file.as_deref(),
        Some("qa.pid")
    );
}

/// A `[daemon]` file that can't be one is refused (E0703, E0702 for the
/// wrong type) with what to write instead.
// describes: "tools/skate-toml/daemon"
#[test]
fn a_daemon_file_that_cant_be_one_is_refused() {
    for (value, code, says, help) in [
        (
            "''",
            "E0703",
            "a file's name can't be empty",
            "write a file, such as `pidFile = '/run/app/app.pid'`, or remove the line",
        ),
        (
            "'~/app.pid'",
            "E0703",
            "`~/app.pid` starts with `~`",
            "write the whole path, such as `pidFile = '/run/app/app.pid'`",
        ),
        (
            "'/run/app/'",
            "E0703",
            "`/run/app/` is a folder, and `pidFile` is a file",
            "name the file in it, such as `pidFile = '/run/app/app.pid'`",
        ),
        (
            "5",
            "E0702",
            "`pidFile` is a file in quotes, such as `'/run/app/app.pid'`",
            "",
        ),
    ] {
        let (_, problems) = check(&format!(
            "[profiles.production.daemon]\npidFile = {value}\n"
        ));
        assert!(
            problems.contains(&format!("error[{code}]")),
            "{value}: {problems}"
        );
        assert!(problems.contains(says), "{value}: {problems}");
        assert!(problems.contains(help), "{value}: {problems}");
    }
    // One file for both would have the log written over the process id.
    let (_, problems) = check(
        "[profiles.production.daemon]\npidFile = '/run/app/app.out'\nlogFile = '/run/app/app.out'\n",
    );
    assert!(
        problems.contains(
            "error[E0703]: `logFile` and `pidFile` are the same file, `/run/app/app.out`"
        ),
        "{problems}"
    );
    assert!(
        problems.contains(
            "give each a file of its own, such as `pidFile = '/run/app/app.pid'` and `logFile = '/run/app/app.log'`"
        ),
        "{problems}"
    );
    // A misspelling is an unknown name with the right one offered.
    let (_, problems) = check("[profiles.production.daemon]\npidfile = 'app.pid'\n");
    assert!(problems.contains("error[E0701]"), "{problems}");
    assert!(problems.contains("did you mean `pidFile`?"), "{problems}");
}

fn entries(list: &[FileEntry]) -> Vec<String> {
    list.iter().map(FileEntry::text).collect()
}

/// `[files]` is every profile's, a profile's own adding to it; with no
/// section, nothing may be opened. The witnesses: development's scratch
/// folder isn't production's, a folder keeps its `/` and a file doesn't,
/// and an entry both lists name is kept once.
// describes: "tools/skate-toml/files"
#[test]
fn files_are_listed_once_and_added_to_by_a_profile() {
    let (empty, problems) = check("");
    assert_eq!(problems, "");
    assert_eq!(production(&empty).files, FileGrants::default());
    let (config, problems) = check(
        "[files]\nread = ['templates/', '/etc/ssl/internal-ca.pem']\nwrite = ['guestbook.sqlite', 'uploads/']\n\n[profiles.development.files]\nwrite = ['scratch/', 'uploads/']\n",
    );
    assert_eq!(problems, "");
    let production = &production(&config).files;
    assert_eq!(
        entries(&production.read),
        ["templates/", "/etc/ssl/internal-ca.pem"]
    );
    assert_eq!(entries(&production.write), ["guestbook.sqlite", "uploads/"]);
    assert!(production.write[1].folder && !production.write[0].folder);
    assert_eq!(production.write[1].path, "uploads");
    let development = &development(&config).files;
    assert_eq!(
        entries(&development.write),
        ["guestbook.sqlite", "uploads/", "scratch/"]
    );
    assert_eq!(development.read, production.read);
}

/// Each entry that can't be one is refused with why and what to write;
/// the near misses beside them are accepted.
// describes: "tools/skate-toml/files"
#[test]
fn a_files_entry_that_says_too_much_or_nothing_is_refused() {
    for (entry, says) in [
        ("", "it's empty"),
        ("/", "every file on the computer"),
        ("./", "the whole working directory"),
        ("~/data/", "`~` isn't expanded"),
        ("../shared/", "a `..` part"),
        ("data/../guestbook.sqlite", "a `..` part"),
        ("uploads/*.png", "not a pattern"),
        ("report?.csv", "not a pattern"),
        ("./guestbook.sqlite", "starts with `./`"),
        ("data\\\\guestbook.sqlite", "has a `\\`"),
        ("data//guestbook.sqlite", "an empty part"),
        ("/proc/self/", "devices and processes"),
        ("/dev/null", "devices and processes"),
    ] {
        let (_, problems) = check(&format!("[files]\nwrite = ['{entry}']\n"));
        assert!(problems.contains("E0703"), "{entry}: {problems}");
        assert!(problems.contains(says), "{entry}: {problems}");
    }
    let (_, problems) = check("[files]\nwrite = ['uploads/', 'uploads/']\n");
    assert!(problems.contains("is listed twice"), "{problems}");
    let (_, problems) = check("[files]\nread = [5]\n");
    assert!(
        problems.contains("a file or folder in quotes"),
        "{problems}"
    );
    // Close to refused, and fine: a dot inside a name, a hidden-looking
    // name, a folder named like a system one but elsewhere.
    let (_, problems) =
        check("[files]\nwrite = ['data/guestbook.v2.sqlite', '.cache/', '/srv/dev/', 'a..b']\n");
    assert_eq!(problems, "");
}

/// `[http] destinations` has moved to `[network]`: the old place is an
/// error whose fix moves the line, for the top level and a profile, and
/// the fixed file reads without problems.
// describes: "tools/skate-toml/network#destinations"
#[test]
fn destinations_in_http_are_moved_to_network() {
    let (codes, fixed) = read_as(
        "[project]\nskate = '0.1'\n\n[http]\ndestinations = ['https://api.stripe.com']\ntrustedOrigins = ['https://admin.example.com']\n",
        "0.1",
    );
    assert_eq!(codes, ["E0701"]);
    assert_eq!(
        fixed,
        "[project]\nskate = '0.1'\n\n[http]\ntrustedOrigins = ['https://admin.example.com']\n\n[network]\ndestinations = ['https://api.stripe.com']\n"
    );
    assert_eq!(read_as(&fixed, "0.1").0, Vec::<String>::new());

    let (codes, fixed) = read_as(
        "[project]\nskate = '0.1'\n\n[profiles.development.http]\ndestinations = ['http://localhost:4010']",
        "0.1",
    );
    assert_eq!(codes, ["E0701"]);
    assert_eq!(
        fixed,
        "[project]\nskate = '0.1'\n\n[profiles.development.http]\n\n\n[profiles.development.network]\ndestinations = ['http://localhost:4010']\n"
    );
    assert_eq!(read_as(&fixed, "0.1").0, Vec::<String>::new());
    let (_, problems) = check("[http]\ndestinations = []\n");
    assert!(
        problems.contains("`destinations` has moved from `[http]` to `[network]`"),
        "{problems}"
    );
}

/// The `[daemon]` table the rotation tests start from.
const LOG_FILE: &str = "[profiles.production.daemon]\nlogFile = 'app.log'\n";

/// `rotateLog` takes the hour counts that divide a day and whole days,
/// each read with its `keepLogs` (decisions: *Daemon mode and server
/// control*, log rotation; `tools/log#rotating`).
// describes: "tools/skate-toml/daemon#rotateLog"
#[test]
fn log_rotation_is_read_at_each_interval_it_allows() {
    let (empty, _) = check(LOG_FILE);
    assert_eq!(production(&empty).daemon.rotation, None);
    for (written, every, seconds) in [
        ("1h", LogInterval::Hours(1), 3_600),
        ("2h", LogInterval::Hours(2), 7_200),
        ("3h", LogInterval::Hours(3), 10_800),
        ("4h", LogInterval::Hours(4), 14_400),
        ("6h", LogInterval::Hours(6), 21_600),
        ("8h", LogInterval::Hours(8), 28_800),
        ("12h", LogInterval::Hours(12), 43_200),
        ("1d", LogInterval::Days(1), 86_400),
        ("7d", LogInterval::Days(7), 604_800),
        ("30d", LogInterval::Days(30), 2_592_000),
    ] {
        let (config, problems) = check(&format!(
            "{LOG_FILE}rotateLog = '{written}'\nkeepLogs = 3\n"
        ));
        assert_eq!(problems, "", "{written}");
        assert_eq!(
            production(&config).daemon.rotation,
            Some(LogRotation { every, keep: 3 }),
            "{written}"
        );
        assert_eq!(every.seconds(), seconds, "{written}");
        assert_eq!(every.to_string(), written);
    }
    // A declared profile isn't told it left rotation out, and may set it.
    let (config, problems) = check(&format!(
        "[profiles.qa.daemon]\nlogFile = 'qa.log'\nrotateLog = '6h'\nkeepLogs = 28\n{DECLARED_QA_SECTIONS}"
    ));
    assert_eq!(problems, "");
    assert_eq!(
        config.profile("qa").unwrap().daemon.rotation,
        Some(LogRotation {
            every: LogInterval::Hours(6),
            keep: 28
        })
    );
}

/// An interval that doesn't divide a day, or isn't one at all, is
/// refused listing the ones that work (E0723); a whole number of days
/// written in hours is moved to days by the fix.
// describes: "tools/skate-toml/daemon#rotateLog"
#[test]
fn a_rotation_interval_that_doesnt_divide_a_day_is_refused_with_the_list() {
    let (config, problems) = check(&format!("{LOG_FILE}rotateLog = '5h'\nkeepLogs = 14\n"));
    assert_eq!(
        problems,
        "error[E0723]: `'5h'` isn't an interval a log can be rotated at
  ╭▸ skate.toml:3:13
  │
3 │ rotateLog = '5h'
  │             ━━━━ the value of `rotateLog`
  │
  ├ note: The log is rotated on boundaries counted in UTC from midnight, so an interval in hours has to divide a day evenly; a longer one is a whole number of days.
  ╰ help: write one of `'1h'`, `'2h'`, `'3h'`, `'4h'`, `'6h'`, `'8h'`, `'12h'`, or a whole number of days such as `'1d'` or `'7d'`

"
    );
    assert_eq!(production(&config).daemon.rotation, None);
    for written in [
        "'0d'", "'0h'", "'90m'", "'daily'", "'1 d'", "'5d '", "'-1d'",
    ] {
        let (_, problems) = check(&format!("{LOG_FILE}rotateLog = {written}\nkeepLogs = 14\n"));
        assert!(
            problems.starts_with(&format!(
                "error[E0723]: `{written}` isn't an interval a log can be rotated at"
            )),
            "{written}: {problems}"
        );
    }
    let (_, problems) = check(&format!("{LOG_FILE}rotateLog = 1\nkeepLogs = 14\n"));
    assert!(
        problems.starts_with("error[E0702]: `rotateLog` is an interval in quotes, such as `'1d'`"),
        "{problems}"
    );
    let text = format!(
        "[project]\nskate = '{}'\n\n{LOG_FILE}rotateLog = '48h'\nkeepLogs = 7\n",
        read_current_minor()
    );
    let (codes, fixed) = read_as(&text, &read_current_minor().to_string());
    assert_eq!(codes, ["E0723"]);
    assert_eq!(fixed, text.replace("'48h'", "'2d'"));
    let (config, problems) = check(&fixed);
    assert_eq!(problems, "");
    assert_eq!(
        production(&config).daemon.rotation,
        Some(LogRotation {
            every: LogInterval::Days(2),
            keep: 7
        })
    );
}

/// `rotateLog` needs `keepLogs` and a `logFile` to rotate, and
/// `keepLogs` needs `rotateLog` (E0724), each refused with the line to
/// add; the lines given make a file with nothing to report.
// describes: "tools/skate-toml/daemon#rotateLog", "tools/skate-toml/daemon#keepLogs"
#[test]
fn rotate_log_and_keep_logs_come_together() {
    let text = format!("{LOG_FILE}rotateLog = '1d'\n");
    let (config, problems) = check(&text);
    assert_eq!(
        problems,
        "error[E0724]: profile `production` rotates its log, and doesn't say how many old logs to keep
  ╭▸ skate.toml:3:13
  │
3 │ rotateLog = '1d'
  │             ━━━━ `rotateLog` needs `keepLogs`
  │
  ├ note: Each rotation leaves a compressed file beside the log, and with no number to keep they would fill the disk; `keepLogs` deletes the older ones.
  ╰ help: add it under `[profiles.production.daemon]`, beside `rotateLog`, to keep two weeks of logs:
              keepLogs = 14

"
    );
    assert_eq!(production(&config).daemon.rotation, None);
    let (_, problems) = check(&format!("{text}keepLogs = 14\n"));
    assert_eq!(problems, "");
    // Two weeks at the interval written.
    for (every, keep) in [("1h", "336"), ("6h", "56"), ("7d", "2"), ("30d", "1")] {
        let (_, problems) = check(&format!("{LOG_FILE}rotateLog = '{every}'\n"));
        assert!(
            problems.contains(&format!("\n              keepLogs = {keep}\n")),
            "{every}: {problems}"
        );
    }

    let text = format!("{LOG_FILE}keepLogs = 14\n");
    let (_, problems) = check(&text);
    assert_eq!(
        problems,
        "error[E0724]: `keepLogs` says how many rotated logs to keep, and profile `production` doesn't rotate its log
  ╭▸ skate.toml:3:12
  │
3 │ keepLogs = 14
  │            ━━ nothing rotated to keep
  │
  ├ note: `keepLogs` belongs to `rotateLog`, the server's own rotation. A log that logrotate rotates is kept by logrotate's own `rotate` count.
  ╰ help: to rotate the log every day at midnight UTC, add this under `[profiles.production.daemon]`, beside `keepLogs`:
              rotateLog = '1d'
          or remove `keepLogs`

"
    );
    let (_, problems) = check(&format!("{text}rotateLog = '1d'\n"));
    assert_eq!(problems, "");

    let text = "[profiles.development.daemon]\nrotateLog = '1d'\nkeepLogs = 14\n";
    let (config, problems) = check(text);
    assert_eq!(
        problems,
        "error[E0724]: profile `development` rotates its log file, and names none
  ╭▸ skate.toml:2:13
  │
2 │ rotateLog = '1d'
  │             ━━━━ `rotateLog` rotates `logFile`
  │
  ├ note: A server started with `-d` writes its log to `logFile`; in the foreground the log goes to standard error, for a supervisor such as systemd to keep.
  ╰ help: name the file under `[profiles.development.daemon]`, beside `rotateLog`:
              logFile = '/var/log/app/app.log'

"
    );
    assert_eq!(development(&config).daemon.rotation, None);
    let (config, problems) = check(&format!("{text}logFile = '/var/log/app/app.log'\n"));
    assert_eq!(problems, "");
    assert_eq!(
        development(&config).daemon.rotation,
        Some(LogRotation {
            every: LogInterval::Days(1),
            keep: 14
        })
    );
    // Both missing are both said; `keepLogs` must be at least one.
    let (_, problems) = check("[profiles.production.daemon]\nrotateLog = '1d'\n");
    assert_eq!(problems.matches("error[E0724]").count(), 2, "{problems}");
    let (_, problems) = check(&format!("{LOG_FILE}rotateLog = '1d'\nkeepLogs = 0\n"));
    assert!(
        problems.starts_with("error[E0703]: this must be a whole number of at least 1"),
        "{problems}"
    );
}

/// `[scripts.<name>]` declares a script: its file, and grants that add to
/// the profile's for that script only, never to the profile itself.
// describes: "tools/skate-toml/scripts"
#[test]
fn a_script_is_declared_with_its_own_grants() {
    let (config, problems) = check(
        "[files]\nread = ['templates/']\n\n[network]\ndestinations = ['https://api.stripe.com']\n\n\
         [scripts.prune]\nentrypoint = 'scripts/prune.sk8'\n\n\
         [scripts.export]\nentrypoint = 'scripts/export.sk8'\n\n\
         [scripts.export.files]\nwrite = ['exports/']\n\n\
         [scripts.export.network]\ndestinations = ['https://reports.example.com']\n\n\
         [scripts.export.daemon]\nlogFile = 'export.log'\n",
    );
    assert_eq!(problems, "");
    let names: Vec<&str> = config.scripts.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["prune", "export"]);
    let export = config.script("export").expect("declared");
    assert_eq!(export.entrypoint, "scripts/export.sk8");
    assert_eq!(
        export.daemon,
        ScriptDaemon {
            log_file: Some("export.log".to_string()),
            pid_file: None,
        }
    );
    assert_eq!(
        config.script("prune").expect("declared").daemon,
        ScriptDaemon::default()
    );
    let production = config.profile("production").expect("built in");
    let for_export = production.for_script(export);
    let texts = |list: &[FileEntry]| list.iter().map(FileEntry::text).collect::<Vec<_>>();
    assert_eq!(texts(&for_export.files.read), ["templates/"]);
    assert_eq!(texts(&for_export.files.write), ["exports/"]);
    let destinations: Vec<String> = for_export
        .destinations
        .iter()
        .map(Destination::text)
        .collect();
    assert_eq!(
        destinations,
        ["https://api.stripe.com", "https://reports.example.com"]
    );
    // The other script, and the profile itself, have only the program's.
    let for_prune = production.for_script(config.script("prune").expect("declared"));
    assert_eq!(texts(&for_prune.files.write), Vec::<String>::new());
    assert_eq!(texts(&production.files.write), Vec::<String>::new());
    assert_eq!(production.destinations.len(), 1);
}

/// A script's name can't hold `.` or `/` (`skate run` would read it as
/// a path), it needs an `entrypoint`, and its table holds nothing else.
// describes: "tools/skate-toml/scripts"
#[test]
fn a_script_table_says_what_it_gets_wrong() {
    let (config, problems) = check("[scripts.'old.prune']\nentrypoint = 'scripts/prune.sk8'\n");
    assert!(
        problems.starts_with(
            "error[E0703]: name the script `old-prune`: a script's name can't hold `.` or `/`"
        ),
        "{problems}"
    );
    assert!(config.scripts.is_empty());
    let (_, problems) = check("[scripts.prune]\n");
    assert!(
        problems.starts_with(
            "error[E0703]: give `[scripts.prune]` its file: `entrypoint = 'scripts/prune.sk8'`"
        ),
        "{problems}"
    );
    let (_, problems) =
        check("[scripts.prune]\nentrypoint = 'scripts/prune.sk8'\nlimits = { memory = '1GB' }\n");
    assert!(problems.contains("`limits`"), "{problems}");
    assert!(problems.contains("`entrypoint`"), "{problems}");
}

/// The `production` profile's `[http]` with `lines` in it.
fn proxy_settings(lines: &str) -> String {
    format!("[profiles.production.http]\n{lines}")
}

/// No proxy is trusted by default; `trustedProxies` reads addresses,
/// ranges and `'unix'`, and a range covers exactly the addresses that
/// share its first bits, in its own family.
// describes: "tools/skate-toml/http#trustedProxies", "tools/skate-toml/http#forwardedHeader"
#[test]
fn trusted_proxies_are_read_with_their_header() {
    let (empty, problems) = check("");
    assert_eq!(problems, "");
    assert_eq!(production(&empty).proxies, Proxies::default());
    let (config, problems) = check(&proxy_settings(
        "trustedProxies = ['127.0.0.1', '10.0.0.0/8', '2001:DB8::/32', 'unix']\nforwardedHeader = 'forwarded'\nscheme = 'https'\n",
    ));
    assert_eq!(problems, "");
    let proxies = &production(&config).proxies;
    assert_eq!(
        proxies.texts(),
        ["127.0.0.1", "10.0.0.0/8", "2001:db8::/32", "unix"]
    );
    assert_eq!(proxies.header, Some(ForwardedHeader::Forwarded));
    assert!(proxies.trusts_unix());
    let trusts = |text: &str| proxies.trusts(text.parse().expect("an address"));
    // The range's edges, and the addresses either side of them.
    assert!(trusts("10.0.0.0") && trusts("10.255.255.255"));
    assert!(!trusts("9.255.255.255") && !trusts("11.0.0.0"));
    assert!(trusts("127.0.0.1") && !trusts("127.0.0.2"));
    assert!(trusts("2001:db8:ffff::1") && !trusts("2001:db9::1"));
    // A dual-stack socket's mapped peer is its IPv4 address.
    assert!(trusts("::ffff:10.1.2.3"));
    // An IPv4 range doesn't cover the IPv6 addresses with the same bits.
    assert!(!trusts("a00::1"));
    // Development has its own settings, none here.
    assert_eq!(development(&config).proxies, Proxies::default());
}

/// An entry that isn't an address, a range or `'unix'` is refused with
/// the entry to write instead, and so is a range that trusts every
/// address.
// describes: "tools/skate-toml/http#trustedProxies"
#[test]
fn a_trusted_proxy_that_isnt_an_address_or_a_range_is_refused() {
    let (config, problems) = check(&proxy_settings(
        "trustedProxies = ['0.0.0.0/0']\nforwardedHeader = 'x-forwarded-for'\nscheme = 'https'\n",
    ));
    assert_eq!(
        problems,
        "error[E0703]: `'0.0.0.0/0'` is every IPv4 address, so anyone could say who the client is
  ╭▸ skate.toml:2:19
  │
2 │ trustedProxies = ['0.0.0.0/0']
  │                   ━━━━━━━━━━━ the value of `trustedProxies`
  │
  ╰ help: list only the addresses your proxies connect from, such as `'127.0.0.1'` for one on this machine or `'10.0.0.0/8'` for a private network

"
    );
    assert!(production(&config).proxies.trusted.is_empty());
    for (entry, says, instead) in [
        ("::/0", "is every IPv6 address", "'10.0.0.0/8'"),
        ("localhost", "is a host name", "`'127.0.0.1'` and `'::1'`"),
        (
            "nginx.internal",
            "isn't an IP address or a CIDR",
            "'10.0.0.0/8'",
        ),
        ("127.0.0.1:80", "has a port", "`'127.0.0.1'`"),
        ("[::1]", "has brackets", "`'::1'`"),
        (
            "10.0.0.0/33",
            "isn't a prefix length for IPv4",
            "`'10.0.0.0/8'`",
        ),
        ("10.0.0.0/08", "isn't a prefix length", "`'10.0.0.0/8'`"),
        ("10.0.0.0/", "isn't a prefix length", "`'10.0.0.0/8'`"),
        (
            "10.1.2.3/8",
            "has bits set past its first 8",
            "`'10.0.0.0/8'`",
        ),
        (
            "::ffff:10.0.0.1",
            "IPv4 address written as IPv6",
            "`'10.0.0.1'`",
        ),
        (
            "::ffff:10.0.0.0/104",
            "IPv4 address written as IPv6",
            "`'10.0.0.0/8'`",
        ),
        ("unix:/run/app.sock", "written `'unix'`", "`'unix'`"),
        ("Unix", "written `'unix'`", "`'unix'`"),
    ] {
        let (_, problems) = check(&proxy_settings(&format!(
            "trustedProxies = ['{entry}']\nforwardedHeader = 'x-forwarded-for'\nscheme = 'https'\n"
        )));
        assert!(
            problems.starts_with("error[E0703]") && problems.contains(says),
            "{entry}: {problems}"
        );
        assert!(problems.contains(instead), "{entry}: {problems}");
        // One mistake, one error: the header isn't also missing a list.
        assert_eq!(problems.matches("error[").count(), 1, "{entry}: {problems}");
    }
    // The narrowest ranges are one address, and are read.
    let (config, problems) = check(&proxy_settings(
        "trustedProxies = ['10.0.0.1/32', '::1/128', '0.0.0.0/1']\nforwardedHeader = 'x-forwarded-for'\nscheme = 'https'\n",
    ));
    assert_eq!(problems, "");
    assert_eq!(
        production(&config).proxies.texts(),
        ["10.0.0.1", "::1", "0.0.0.0/1"]
    );
    let (_, problems) = check(&proxy_settings("trustedProxies = [8080]\n"));
    assert!(
        problems.starts_with("error[E0702]: `trustedProxies` is an address or a CIDR in quotes"),
        "{problems}"
    );
}

/// `forwardedHeader` is one of the two headers, lowercase; one in
/// capitals is told to write it in lowercase, and any other header
/// lists the two.
// describes: "tools/skate-toml/http#forwardedHeader"
#[test]
fn a_forwarded_header_the_server_doesnt_read_is_refused() {
    let lines = |header: &str| {
        proxy_settings(&format!(
            "trustedProxies = ['127.0.0.1']\nforwardedHeader = '{header}'\nscheme = 'https'\n"
        ))
    };
    let (config, problems) = check(&lines("x-forwarded-for"));
    assert_eq!(problems, "");
    assert_eq!(
        production(&config).proxies.header,
        Some(ForwardedHeader::XForwardedFor)
    );
    let (_, problems) = check(&lines("X-Forwarded-For"));
    assert!(
        problems.contains("`'X-Forwarded-For'` isn't a header the server reads the client from")
            && problems.contains("write it in lowercase: `forwardedHeader = 'x-forwarded-for'`"),
        "{problems}"
    );
    let (_, problems) = check(&lines("x-real-ip"));
    assert!(
        problems.contains("`'x-forwarded-for'`") && problems.contains("`'forwarded'`"),
        "{problems}"
    );
}

/// `trustedProxies` needs `forwardedHeader` and the reverse (E0768),
/// each with the line to add; with both, nothing is reported.
// describes: "tools/skate-toml/http#trustedProxies", "tools/skate-toml/http#forwardedHeader"
#[test]
fn trusted_proxies_and_forwarded_header_come_together() {
    let (config, problems) = check(&proxy_settings(
        "trustedProxies = ['127.0.0.1']\nscheme = 'https'\n",
    ));
    assert_eq!(
        problems,
        "error[E0768]: profile `production` trusts proxies, and doesn't say which header they name the client in
  ╭▸ skate.toml:2:18
  │
2 │ trustedProxies = ['127.0.0.1']
  │                  ━━━━━━━━━━━━━ `trustedProxies` needs `forwardedHeader`
  │
  ├ note: Only the one header your proxy sets is read: trusting both would let a client send the one the proxy doesn't overwrite.
  ╰ help: add the header your proxy sets under `[profiles.production.http]`, beside `trustedProxies` (`'forwarded'` for RFC 7239's):
              forwardedHeader = 'x-forwarded-for'

"
    );
    // Refused, so nothing is trusted.
    assert_eq!(production(&config).proxies, Proxies::default());
    let (_, problems) = check(&proxy_settings("forwardedHeader = 'forwarded'\n"));
    assert_eq!(
        problems,
        "error[E0768]: profile `production` reads `forwarded`, and trusts no proxy to send it
  ╭▸ skate.toml:2:19
  │
2 │ forwardedHeader = 'forwarded'
  │                   ━━━━━━━━━━━ `forwardedHeader` needs `trustedProxies`
  │
  ├ note: Anyone can send the header, so it's read only from a peer the profile trusts; with none, it's never read.
  ╰ help: list the addresses your proxies connect from under `[profiles.production.http]`, beside `forwardedHeader`, such as nginx on this machine:
              trustedProxies = ['127.0.0.1']
          or remove `forwardedHeader`

"
    );
    // An empty list trusts no proxy either.
    let (_, problems) = check(&proxy_settings(
        "trustedProxies = []\nforwardedHeader = 'forwarded'\n",
    ));
    assert!(problems.starts_with("error[E0768]"), "{problems}");
    // An empty list alone is the default, written out.
    let (_, problems) = check(&proxy_settings("trustedProxies = []\n"));
    assert_eq!(problems, "");
    // The lines each help gives make a file with nothing to report.
    let (_, problems) = check(&proxy_settings(
        "trustedProxies = ['127.0.0.1']\nforwardedHeader = 'x-forwarded-for'\nscheme = 'https'\n",
    ));
    assert_eq!(problems, "");
    // A declared profile needn't write either: trusting no proxy is
    // the usual case, as an empty `trustedOrigins` is.
    let (config, problems) = check(&format!(
        "{QA}\n[profiles.qa.http]\ntrustedProxies = ['10.0.0.0/8']\nforwardedHeader = 'x-forwarded-for'\nscheme = 'https'\n"
    ));
    assert_eq!(problems, "");
    let qa = config.profile("qa").expect("the qa profile");
    assert_eq!(qa.proxies.texts(), ["10.0.0.0/8"]);
    let (_, problems) = check(QA);
    assert_eq!(problems, "");
}

/// Behind a trusted proxy the scheme is what `scheme` says, so it's
/// required beside `trustedProxies`, and refused without one: each with
/// the line to write (E0768). Per profile only (E0704).
// describes: "tools/skate-toml/http#scheme"
#[test]
fn a_scheme_comes_with_trusted_proxies() {
    let (config, problems) = check(&proxy_settings(
        "trustedProxies = ['127.0.0.1']\nforwardedHeader = 'x-forwarded-for'\nscheme = 'http'\n",
    ));
    assert_eq!(problems, "");
    assert_eq!(production(&config).proxies.scheme, Some(Scheme::Http));
    let (config, problems) = check(&proxy_settings(
        "trustedProxies = ['127.0.0.1']\nforwardedHeader = 'x-forwarded-for'\n",
    ));
    assert_eq!(
        problems,
        "error[E0768]: profile `production` trusts proxies, and doesn't say whether clients reach them over HTTPS
  ╭▸ skate.toml:2:18
  │
2 │ trustedProxies = ['127.0.0.1']
  │                  ━━━━━━━━━━━━━ `trustedProxies` needs `scheme`
  │
  ├ note: No header is read for the scheme, since a client can send one the proxy passes on: behind a proxy, `request.url`'s scheme is the one you write.
  ╰ help: add how clients reach your proxy under `[profiles.production.http]`, beside `trustedProxies`:
              scheme = 'https'

"
    );
    // Refused, so nothing is trusted.
    assert_eq!(production(&config).proxies, Proxies::default());
    let (_, problems) = check(&proxy_settings("scheme = 'https'\n"));
    assert_eq!(
        problems,
        "error[E0768]: profile `production` says how clients reach its proxies, and trusts no proxy
  ╭▸ skate.toml:2:10
  │
2 │ scheme = 'https'
  │          ━━━━━━━ `scheme` needs `trustedProxies`
  │
  ├ note: Without a proxy, a request's scheme is the one it connected with, so the server doesn't need `scheme`.
  ╰ help: list the addresses your proxies connect from under `[profiles.production.http]`, beside `scheme`, such as nginx on this machine:
              trustedProxies = ['127.0.0.1']
          or remove `scheme`

"
    );
    let (_, problems) = check(&proxy_settings("scheme = 'HTTPS'\n"));
    assert!(
        problems.starts_with("error[E0703]: `'HTTPS'` isn't a scheme the server serves")
            && problems.contains("write `scheme = 'https'`"),
        "{problems}"
    );
    let (_, problems) = check("[http]\nscheme = 'https'\n");
    assert!(
        problems.starts_with("error[E0704]: `scheme` belongs to a profile"),
        "{problems}"
    );
}

/// `blockedCidrs` reads IPv4 addresses and ranges, and a profile's
/// list adds to the top-level one; a bare IPv6 address is refused with
/// its `/64` as the fix, and so is a range that would refuse everyone, a
/// trusted proxy or this machine (E0703).
// describes: "tools/skate-toml/http#blockedCidrs"
#[test]
fn blocked_cidrs_are_read_and_added_to_by_a_profile() {
    let (config, problems) = check(
        "[http]\nblockedCidrs = ['203.0.113.7/32', '198.51.100.0/24']\n\n[profiles.production.http]\nblockedCidrs = ['2001:db8:42::/64', '198.51.100.0/24', '2001:DB8::7/128']\n",
    );
    assert_eq!(problems, "");
    let shown: Vec<String> = production(&config)
        .blocked_cidrs
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        shown,
        [
            "203.0.113.7/32",
            "198.51.100.0/24",
            "2001:db8:42::/64",
            "2001:db8::7/128"
        ]
    );
    let development = config.profile("development").expect("development");
    assert_eq!(development.blocked_cidrs.len(), 2);

    let (_, problems) = check("[http]\nblockedCidrs = ['2001:db8::7']\n");
    assert_eq!(
        problems,
        "error[E0703]: `'2001:db8::7'` is one IPv6 address, and a client is usually given the whole `/64` it's in, so it could move to the next address
  ╭▸ skate.toml:2:17
  │
2 │ blockedCidrs = ['2001:db8::7']
  │                 ━━━━━━━━━━━━━ the value of `blockedCidrs`
  │
  ╰ help: block the `/64` it's in, `'2001:db8::/64'`, or write the one address as `'2001:db8::7/128'`

"
    );
    for (entry, problem) in [
        (
            "0.0.0.0/0",
            "`'0.0.0.0/0'` is every IPv4 address, so every client would be refused",
        ),
        (
            "198.51.100.7/24",
            "`'198.51.100.7/24'` has bits set past its first 24, so it's an address, not the start of a CIDR",
        ),
        (
            "::ffff:192.0.2.1",
            "`'::ffff:192.0.2.1'` is an IPv4 address written as IPv6, and the server reads such a client as its IPv4 address",
        ),
        ("bad.example", "`'bad.example'` isn't a CIDR"),
        (
            "203.0.113.7",
            "`'203.0.113.7'` is one address, and each entry of `blockedCidrs` is a CIDR",
        ),
        (
            "127.0.0.0/8",
            "`'127.0.0.0/8'` holds this machine's loopback address, `127.0.0.1`",
        ),
        (
            "::1/128",
            "`'::1/128'` holds this machine's loopback address, `::1`",
        ),
    ] {
        let (_, problems) = check(&format!("[http]\nblockedCidrs = ['{entry}']\n"));
        assert!(
            problems.starts_with(&format!("error[E0703]: {problem}\n")),
            "{entry}: {problems}"
        );
    }
    // A trusted proxy, by the top-level list or the profile's own.
    let (_, problems) = check(
        "[http]\nblockedCidrs = ['10.0.0.0/8']\n\n[profiles.production.http]\ntrustedProxies = ['10.1.2.3']\nforwardedHeader = 'x-forwarded-for'\nscheme = 'https'\n",
    );
    assert!(
        problems.starts_with(
            "error[E0703]: `'10.0.0.0/8'` holds `'10.1.2.3'`, a proxy profile `production` trusts\n"
        ),
        "{problems}"
    );
}

/// The top-level `[http]` holds `trustedOrigins`, and refuses the
/// proxies, which are a deployment's (E0704).
// describes: "tools/skate-toml/http#trustedProxies"
#[test]
fn trusted_proxies_belong_to_a_profile() {
    let (_, problems) =
        check("[http]\ntrustedProxies = ['127.0.0.1']\nforwardedHeader = 'x-forwarded-for'\n");
    assert!(
        problems.contains("error[E0704]: `trustedProxies` belongs to a profile")
            && problems.contains("error[E0704]: `forwardedHeader` belongs to a profile")
            && problems.contains("such as `[profiles.production.http]`"),
        "{problems}"
    );
}

/// A folder may be listed when a folder entry, under `read` or `write`,
/// is it or holds it, by whole names; a file's entry never lets its
/// folder be listed, and a `..` is never read.
// describes: "tools/skate-toml/files"
#[test]
fn a_folder_entry_lets_its_folder_and_what_is_in_it_be_listed() {
    let (config, problems) =
        check("[files]\nread = ['docs/', 'notes/today.txt']\nwrite = ['uploads/']\n");
    assert_eq!(problems, "");
    let files = &production(&config).files;
    let at = std::path::Path::new("/app");
    for listed in [
        "docs",
        "docs/",
        "./docs",
        "docs/std",
        "uploads/",
        "/app/docs",
    ] {
        assert!(files.allows_listing(at, listed), "{listed}");
    }
    for refused in [
        "notes",
        "notes/",
        ".",
        "",
        "docs2",
        "documents",
        "docs/../notes",
    ] {
        assert!(!files.allows_listing(at, refused), "{refused}");
    }
}

/// A reference entry gives a setting's value, default and place: a
/// profile's setting a declared profile must write, one whose
/// development default differs, and a list written at the top, in a
/// profile and in a script, which a declared profile may leave out.
// describes: "tools/skate-toml#profiles"
#[test]
fn the_reference_says_where_each_setting_goes_and_its_default() {
    let pages = reference::write_reference_pages();
    let page = |name: &str| {
        pages
            .iter()
            .find(|page| page.name == name)
            .unwrap_or_else(|| panic!("no `{name}` page"))
            .text
            .as_str()
    };
    let server = page("server");
    assert!(server.starts_with("# [server]\n\nHow `skate serve` listens and runs requests.\n"));
    assert!(server.contains(concat!(
        "## address {#address}\n\n",
        "Where to listen: a TCP address (`'127.0.0.1:8080'`, `'0.0.0.0:80'`, `'[::1]:8080'`), ",
        "or a Unix socket (`'unix:/run/app.sock'`). Run behind a reverse proxy that handles TLS.\n\n",
        "A socket's path needs no [`[files]`](files.md) entry: the setting is the declaration.\n\n",
        "- **Value:** Text: a TCP address, `'127.0.0.1:8080'`, `'0.0.0.0:80'`, or `'[::1]:8080'`, ",
        "or a Unix socket, `'unix:/run/app.sock'`.\n",
        "- **Default:** `'127.0.0.1:8080'`\n",
        "- **Where:** `[profiles.<name>.server]`. A profile you declare must set it (E0705).\n\n",
        "```toml\n[profiles.production.server]\naddress = '127.0.0.1:8080'\n```\n",
    )));
    assert!(
        page("log")
            .contains("- **Default:** `'info'` in `production`, `'debug'` in `development`\n")
    );
    assert!(page("files").contains(
        "- **Where:** `[files]`, `[profiles.<name>.files]`, and `[scripts.<name>.files]`. \
         Optional in a profile you declare.\n"
    ));
    // A script's own daemon files aren't the server's, so they're on the
    // scripts page, and the daemon page names only profiles.
    assert!(page("scripts").contains("### daemon.logFile {#daemon.logFile}\n"));
    assert!(!page("daemon").contains("scripts.<name>"));
}

/// Every example in the `skate.toml` reference is a file Skate reads
/// without a problem, so a reader can copy any of them.
#[test]
fn every_example_in_the_reference_is_a_valid_file() {
    let mut examples = 0;
    for page in reference::write_reference_pages() {
        let mut lines = page.text.lines();
        while let Some(line) = lines.next() {
            if line != "```toml" {
                continue;
            }
            let block: Vec<&str> = lines.by_ref().take_while(|line| *line != "```").collect();
            let text = block.join("\n") + "\n";
            let (_, problems) = check(&text);
            assert_eq!(problems, "", "{}.md:\n{text}", page.name);
            examples += 1;
        }
    }
    assert!(examples > 40, "{examples} examples");
}
