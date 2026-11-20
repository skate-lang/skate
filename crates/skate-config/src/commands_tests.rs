//! `[commands]`: what `skate.toml` lets a program run.

use super::*;
use skate_diagnostics::{Files, render_human};

fn check(text: &str) -> (Config, String) {
    let mut files = Files::new();
    let file = files.add(FILE_NAME, text);
    let (config, mut diagnostics) = parse(text, file);
    diagnostics.retain(|d| d.code != "E0718");
    (config, render_human(&diagnostics, &files, false))
}

fn profile<'a>(config: &'a Config, name: &str) -> &'a Profile {
    config.profile(name).expect("the profile")
}

fn programs(profile: &Profile) -> Vec<String> {
    profile.commands.texts()
}

/// `[commands] run` is every profile's, a profile's own adds to it and a
/// script's to both, for that script only; with none, nothing runs. The
/// witnesses: development's tool isn't production's, the other script
/// gets nothing of the first's, a declared profile needn't write a
/// `[commands]` at all, and `maximum` is per profile, 4 unless written.
#[test]
fn commands_are_listed_once_and_added_to_by_a_profile_and_a_script() {
    let (empty, problems) = check("");
    assert_eq!(problems, "");
    assert!(profile(&empty, "production").commands.run.is_empty());
    assert_eq!(profile(&empty, "production").commands.maximum, 4);
    let (config, problems) = check(
        "[commands]\nrun = ['git', '/usr/bin/convert']\n\n[profiles.development.commands]\nrun = ['tidy']\nmaximum = 2\n\n[profiles.qa.server]\naddress = '127.0.0.1:9000'\nworkers = 2\nqueue = { capacity = 8, wait = '5s' }\nshutdown_timeout = '5s'\n[profiles.qa.limits]\ntime = '5s'\nmemory = '64MB'\nshared = '96MB'\nbody = '1MB'\n[profiles.qa.websockets]\nmaximum = 16\nmessage = '4KB'\nstate = '1KB'\nbuffer = '16KB'\nping = '5s'\n[profiles.qa.eventStreams]\nmaximum = 64\nbuffer = '64KB'\nping = '30s'\n\n[profiles.qa.log]\nminimum_level = 'info'\nrequests = false\n[profiles.qa.timers]\nmaximum = 100000\n[profiles.qa.subscriptions]\nmaximum = 10000\nmessage = '64KB'\nbuffer = '1MB'\n\n[scripts.archiver]\nentrypoint = 'scripts/archiver.sk8'\n[scripts.archiver.commands]\nrun = ['pg_dump', 'git']\n\n[scripts.prune]\nentrypoint = 'scripts/prune.sk8'\n",
    );
    assert_eq!(problems, "");
    let production = profile(&config, "production");
    assert_eq!(programs(production), ["git", "/usr/bin/convert"]);
    assert_eq!(production.commands.maximum, 4);
    let development = profile(&config, "development");
    assert_eq!(programs(development), ["git", "/usr/bin/convert", "tidy"]);
    assert_eq!(development.commands.maximum, 2);
    assert_eq!(
        programs(profile(&config, "qa")),
        ["git", "/usr/bin/convert"]
    );
    let archiver = config.script("archiver").expect("declared");
    assert_eq!(
        programs(&production.for_script(archiver)),
        ["git", "/usr/bin/convert", "pg_dump"]
    );
    let prune = config.script("prune").expect("declared");
    assert_eq!(
        programs(&production.for_script(prune)),
        ["git", "/usr/bin/convert"]
    );
    assert!(!production.commands.lists("pg_dump"));
    // An entry is matched exactly: `git` is not `/usr/bin/git`, nor
    // `/usr/bin/convert` `convert`.
    assert!(production.commands.lists("git"));
    assert!(!production.commands.lists("/usr/bin/git"));
    assert!(!production.commands.lists("convert"));
}

/// Each entry that isn't one exact program is refused, saying why and
/// what to write; `maximum` outside a profile is too.
#[test]
fn a_command_that_isnt_one_exact_program_is_refused() {
    for (entry, says) in [
        ("", "it's empty"),
        ("~/bin/tool", "`~` isn't expanded"),
        ("git*", "an entry is one exact program, never a pattern"),
        ("/usr/bin/", "it's a folder"),
        ("bin/git", "a path to a program is absolute"),
        ("./git", "a path to a program is absolute"),
        ("/usr/bin/../bin/git", "it has a `.` or `..` part"),
        ("/usr//bin/git", "it has an empty part"),
        (" git", "it starts or ends with a space"),
    ] {
        let (config, problems) = check(&format!("[commands]\nrun = ['{entry}']\n"));
        assert!(
            problems.contains(&format!(
                "error[E0703]: `'{entry}'` can't be a `[commands] run` entry: {says}"
            )),
            "{entry}: {problems}"
        );
        // A list with a mistake in it keeps the default, which runs
        // nothing.
        assert!(
            profile(&config, "production").commands.run.is_empty(),
            "{entry}"
        );
    }
    let (_, problems) = check("[commands]\nrun = ['git', 'git']\n");
    assert!(problems.contains("`'git'` is listed twice"), "{problems}");
    let (_, problems) = check("[commands]\nrun = 'git'\n");
    assert!(
        problems.contains("a list of programs, such as `['git']`"),
        "{problems}"
    );
    let (_, problems) = check("[commands]\nrun = ['git']\nmaximum = 2\n");
    assert!(
        problems.contains("error[E0704]: `maximum` belongs to a profile")
            && problems.contains("[profiles.production.commands]"),
        "{problems}"
    );
}

/// A shell or an interpreter is known by its last part, written bare or
/// as a path; a program merely named like one isn't.
#[test]
fn a_shell_is_known_by_its_name() {
    assert!(is_shell("sh"));
    assert!(is_shell("/bin/bash"));
    assert!(is_shell("python3"));
    assert!(is_shell("/usr/bin/env"));
    assert!(!is_shell("git"));
    assert!(!is_shell("/opt/shell/convert"));
    assert!(!is_shell("shasum"));
}
