//! `[commands]`: the programs a project may run with `@skate.command`'s
//! `Command`, each an exact program, and how many may run at once.
//!
//! A program, once started, is outside every check Skate makes: it reads
//! any file its user can and connects anywhere. So the list says which
//! programs, never what they do, and with none listed nothing runs.

use std::ops::Range;
use std::path::{Path, PathBuf};

/// A profile's `[commands]`: the top-level `run` with its own added, and
/// its `maximum`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandGrants {
    pub run: Vec<CommandEntry>,
    /// How many may run at once in this process.
    pub maximum: usize,
}

impl Default for CommandGrants {
    fn default() -> Self {
        CommandGrants {
            run: Vec::new(),
            maximum: DEFAULT_MAXIMUM,
        }
    }
}

/// `[profiles.<name>.commands] maximum` when it isn't written.
pub const DEFAULT_MAXIMUM: usize = 4;

impl CommandGrants {
    /// Whether `program`, as `Command.configure` is given it, is listed:
    /// it must equal an entry, character for character.
    pub fn lists(&self, program: &str) -> bool {
        self.run.iter().any(|entry| entry.program == program)
    }

    /// The entries, as written.
    pub fn texts(&self) -> Vec<String> {
        self.run.iter().map(|entry| entry.program.clone()).collect()
    }
}

/// One `[commands] run` entry: an absolute path, or a bare name found on
/// `PATH` once, as the server starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandEntry {
    /// As written: `'git'` or `'/usr/bin/git'`.
    pub program: String,
    /// Where the entry is written, for a message about it.
    pub at: Range<usize>,
}

impl CommandEntry {
    /// Whether it's a bare name, which is looked up on `PATH`.
    pub fn is_bare(&self) -> bool {
        !self.program.contains('/')
    }
}

/// Programs that run whatever they're told to: listing one lets the
/// project run any program, so `skate check` warns.
pub const SHELLS: &[&str] = &[
    "sh", "bash", "zsh", "dash", "ksh", "fish", "csh", "tcsh", "env", "sudo", "doas", "xargs",
    "nohup", "nice", "timeout", "python", "python3", "node", "perl", "ruby", "php", "lua", "deno",
    "bun",
];

/// Whether `program` (an entry as written) is one of [`SHELLS`], by its
/// last part: `/bin/sh` is `sh`.
pub fn is_shell(program: &str) -> bool {
    let name = program.rsplit('/').next().unwrap_or(program);
    SHELLS.contains(&name)
}

/// Why `text` can't be a `[commands] run` entry, with the help to give,
/// or `None` when it can be.
pub fn command_entry_problem(text: &str) -> Option<(String, String)> {
    let refuse = |what: &str, help: &str| {
        Some((
            format!("`'{text}'` can't be a `[commands] run` entry: {what}"),
            help.to_string(),
        ))
    };
    let bare_or_absolute = "write the program's bare name, such as `'git'`, which is found on `PATH` as the server starts, or its absolute path, such as `'/usr/bin/git'`";
    if text.is_empty() {
        return refuse("it's empty", bare_or_absolute);
    }
    if text.contains('\0') {
        return refuse("it holds a NUL character", bare_or_absolute);
    }
    if text.trim() != text {
        return refuse(
            "it starts or ends with a space",
            &format!("write it without the space: `'{}'`", text.trim()),
        );
    }
    if text.starts_with('~') {
        return refuse(
            "`~` isn't expanded",
            "write the absolute path, such as `'/home/deploy/bin/tool'`",
        );
    }
    if text.contains(['*', '?', '[', ']', '{', '}']) {
        return refuse(
            "an entry is one exact program, never a pattern",
            "list each program on its own, such as `'git'`",
        );
    }
    if text.ends_with('/') {
        return refuse(
            "it's a folder, and an entry is one program",
            "list each program in the folder on its own, such as `'/opt/tools/convert'`",
        );
    }
    if text.contains('/') {
        if !text.starts_with('/') {
            return refuse(
                "a path to a program is absolute, since a relative one would depend on the folder the server started in",
                bare_or_absolute,
            );
        }
        if text.split('/').any(|part| part == ".." || part == ".") {
            return refuse(
                "it has a `.` or `..` part",
                &format!(
                    "write the path without it, such as `'{}'`",
                    normal(Path::new(text)).display()
                ),
            );
        }
        if text.contains("//") {
            return refuse(
                "it has an empty part",
                &format!("write it with one `/`: `'{}'`", text.replace("//", "/")),
            );
        }
    }
    None
}

/// `path` with `.` and `..` worked out, lexically, for a help's example.
fn normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}
