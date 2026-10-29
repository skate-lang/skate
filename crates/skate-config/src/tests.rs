use super::*;
use skate_diagnostics::{Files, render_human};

fn check(text: &str) -> (Config, String) {
    let mut files = Files::new();
    let file = files.add(FILE_NAME, text);
    let (config, diagnostics) = parse(text, file);
    (config, render_human(&diagnostics, &files, false))
}

#[test]
fn an_empty_file_has_every_default() {
    let (config, problems) = check("");
    assert_eq!(problems, "");
    assert_eq!(config.project.source, "src");
    assert_eq!(config.project.entrypoint, "index.sk8");
    assert_eq!(config.server.address, Address::Tcp("127.0.0.1:8080".into()));
    assert!(config.server.workers.minimum() >= 1);
    assert_eq!(config.server.queue.capacity, 256);
    assert_eq!(config.server.queue.wait, Duration::from_secs(10));
    assert_eq!(config.server.shutdown_timeout, Duration::from_secs(30));
    assert_eq!(config.limits.time, Duration::from_secs(30));
    assert_eq!(config.limits.memory, 128 << 20);
    assert_eq!(config.limits.body, 8 << 20);
}

#[test]
fn settings_are_read() {
    let (config, problems) = check(
        "[project]\nsource = 'app'\n\n[server]\naddress = 'unix:/run/app.sock'\nworkers = { minimum = 2, maximum = 16 }\nqueue = { wait = '500ms' }\n\n[limits]\ntime = '2m'\nmemory = '1GB'\nbody = '512KB'\n",
    );
    assert_eq!(problems, "");
    assert_eq!(config.project.source, "app");
    assert_eq!(config.server.address, Address::Unix("/run/app.sock".into()));
    assert_eq!(
        config.server.workers,
        Workers::Range {
            minimum: 2,
            maximum: 16
        }
    );
    assert_eq!(config.server.queue.capacity, 256);
    assert_eq!(config.server.queue.wait, Duration::from_millis(500));
    assert_eq!(config.limits.time, Duration::from_secs(120));
    assert_eq!(config.limits.memory, 1 << 30);
    assert_eq!(config.limits.body, 512 << 10);
    let (config, _) = check("[server]\nworkers = 3\naddress = '[::1]:0'\n");
    assert_eq!(config.server.workers, Workers::Fixed(3));
}

#[test]
fn mistakes() {
    let cases = [
        "[server\n",
        "[sever]\n",
        "[server]\nadress = '127.0.0.1:80'\n",
        "[server]\nqueue = { capacty = 10 }\n",
        "[limits]\ntime = 30\n",
        "[limits]\nmemory = '128 MB'\n",
        "[limits]\ntime = '30sec'\n",
        "[limits]\nbody = '0B'\n",
        "[server]\naddress = 'localhost'\n",
        "[server]\naddress = '::1:80'\n",
        "[server]\nworkers = 0\n",
        "[server]\nworkers = { minimum = 8, maximum = 2 }\n",
        "[server]\nworkers = { minimum = 2 }\n",
        "server = 1\n",
        "[project]\nsource = ''\n",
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
    assert_eq!(config.limits, defaults.limits);
    assert_eq!(config.server.queue, defaults.server.queue);
    insta::assert_snapshot!(text);
}

/// A commented-out setting line: `# name = value`.
fn rest_is_setting(line: &str) -> bool {
    line.strip_prefix("# ").is_some_and(|rest| {
        rest.split_once(" = ")
            .is_some_and(|(name, _)| name.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
    })
}
