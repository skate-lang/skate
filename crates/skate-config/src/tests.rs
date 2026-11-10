use super::*;
use skate_diagnostics::{Files, render_human};

fn check(text: &str) -> (Config, String) {
    let mut files = Files::new();
    let file = files.add(FILE_NAME, text);
    let (config, diagnostics) = parse(text, file);
    (config, render_human(&diagnostics, &files, false))
}

fn production(config: &Config) -> &Profile {
    config.profile("production").expect("production")
}

fn development(config: &Config) -> &Profile {
    config.profile("development").expect("development")
}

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
    assert_eq!(production.server.shutdown_timeout, Duration::from_secs(30));
    assert_eq!(production.limits.time, Duration::from_secs(30));
    assert_eq!(production.limits.memory, 128 << 20);
    assert_eq!(production.limits.body, 8 << 20);
    assert_eq!(
        production.log,
        LogSettings {
            minimum_level: Level::Info,
            requests: false
        }
    );
    assert!(!production.is_development());
}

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
    assert!(development.is_development());
}

#[test]
fn settings_are_read() {
    let (config, problems) = check(
        "[project]\nsource = 'app'\n\n[profiles.production.server]\naddress = 'unix:/run/app.sock'\nworkers = { minimum = 2, maximum = 16 }\nqueue = { wait = '500ms' }\n\n[profiles.production.limits]\ntime = '2m'\nmemory = '1GB'\nbody = '512KB'\n\n[profiles.production.log]\nminimum_level = 'warning'\nrequests = true\n",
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
    assert_eq!(production.limits.time, Duration::from_secs(120));
    assert_eq!(production.limits.memory, 1 << 30);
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
    assert_eq!(development.limits.time, Duration::from_secs(30));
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

/// Every setting a declared profile must write, in TOML.
const QA: &str = "[profiles.qa.server]\naddress = '127.0.0.1:9000'\nworkers = 2\nqueue = { capacity = 16, wait = '5s' }\nshutdown_timeout = '10s'\n\n[profiles.qa.limits]\ntime = '10s'\nmemory = '64MB'\nbody = '1MB'\n\n[profiles.qa.log]\nminimum_level = 'debug'\nrequests = true\n";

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
    assert_eq!(qa.server.shutdown_timeout, Duration::from_secs(10));
    assert_eq!(qa.limits.memory, 64 << 20);
    assert_eq!(
        qa.log,
        LogSettings {
            minimum_level: Level::Debug,
            requests: true
        }
    );
    // Only the built-in development profile shows detailed error pages,
    // whatever a declared profile's settings are.
    assert!(!qa.is_development());
}

#[test]
fn a_declared_profile_must_set_every_setting() {
    let (_, problems) = check("[profiles.qa.server]\nworkers = 2\n");
    assert!(
        problems.contains("error[E0705]: profile `qa` doesn't set 9 settings"),
        "{problems}"
    );
    for line in [
        "server.address = '127.0.0.1:8080'",
        "server.queue.capacity = 256",
        "server.queue.wait = '10s'",
        "server.shutdown_timeout = '30s'",
        "limits.time = '30s'",
        "limits.memory = '128MB'",
        "limits.body = '8MB'",
        "log.minimum_level = 'info'",
        "log.requests = false",
    ] {
        assert!(problems.contains(line), "{line}: {problems}");
    }
    assert!(!problems.contains("server.workers ="), "{problems}");
    // A setting written but wrong is reported for being wrong, not again
    // for being missing.
    let wrong = QA.replace("minimum_level = 'debug'", "minimum_level = 'loud'");
    let (_, problems) = check(&wrong);
    assert!(problems.contains("E0703"), "{problems}");
    assert!(!problems.contains("E0705"), "{problems}");
}

#[test]
fn a_built_in_profile_may_set_only_some_settings() {
    for text in [
        "[profiles.production.server]\nworkers = 2\n",
        "[profiles.development.log]\nrequests = false\n",
    ] {
        assert_eq!(check(text).1, "", "{text}");
    }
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
        "[profiles.production.limits]\ntime = '30sec'\n",
        "[profiles.production.limits]\nbody = '0B'\n",
        "[profiles.production.server]\naddress = 'localhost'\n",
        "[profiles.production.server]\naddress = '::1:80'\n",
        "[profiles.production.server]\nworkers = 0\n",
        "[profiles.production.server]\nworkers = { minimum = 8, maximum = 2 }\n",
        "[profiles.production.server]\nworkers = { minimum = 2 }\n",
        "[profiles.production.sever]\n",
        "[profiles.production.log]\nminimum_level = 'warn'\n",
        "[profiles.production.log]\nrequests = 'yes'\n",
        "[profiles.prodution.server]\nworkers = 2\n",
        "profiles = 1\n",
        "[project]\nsource = ''\n",
        "[server]\naddress = '0.0.0.0:80'\n",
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
            Some(rest) if rest_is_setting(line) => rest.to_string(),
            _ => line.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n");
    let (config, problems) = check(&uncommented);
    assert_eq!(problems, "", "{uncommented}");
    let (defaults, _) = check("");
    assert_eq!(config.project, defaults.project);
    for name in ["development", "production"] {
        let (written, default) = (
            config.profile(name).unwrap(),
            defaults.profile(name).unwrap(),
        );
        assert_eq!(written.limits, default.limits, "{name}");
        assert_eq!(written.server.queue, default.server.queue, "{name}");
        assert_eq!(written.log, default.log, "{name}");
    }
    insta::assert_snapshot!(text);
}

/// A commented-out setting line: `# name = value`.
fn rest_is_setting(line: &str) -> bool {
    line.strip_prefix("# ").is_some_and(|rest| {
        rest.split_once(" = ")
            .is_some_and(|(name, _)| name.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
    })
}
