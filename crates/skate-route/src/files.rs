//! What `addFiles` reads from its arguments before it adds a route per
//! file: the URL prefix the files go under, the folder cut from the
//! front of each file's path, and the characters a file's path may have
//! to become a route as it's written. The checker reads a literal
//! `prefix` and `folder` with these, and the runtime the rest.
//!
//! And the path `file.toHashedPath(prefix)` gives an embedded file: its
//! name with the start of its hash before the extension, under a prefix
//! of folders, which the checker reads for a literal prefix and a file
//! it can trace, and the runtime for the rest.

use crate::{PrefixProblem, check_prefix};

/// Checks `addFiles`' prefix: `/`, for files at the top of the site, or
/// a group's prefix, fixed segments starting with `/` and not ending
/// with one.
pub fn check_files_prefix(prefix: &str) -> Result<(), PrefixProblem> {
    if prefix == "/" {
        return Ok(());
    }
    check_prefix(prefix)
}

/// What's wrong with the folder `addFiles` cuts from the front of each
/// file's path, which is written as a file's path is: parts joined by
/// `/`, none empty or starting with `.`, and no pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderProblem {
    /// `''`: `addFiles` cuts `folder/` from each file's path, so a file
    /// beside `skate.toml`, in no folder, can't be one of its files.
    Empty,
    /// `/dist`: a file's path starts from the project's folder, with no
    /// `/`. The fix removes it.
    LeadingSlash,
    /// `dist/`: the `/` between the folder and the rest is `addFiles`'
    /// own. The fix removes it.
    TrailingSlash,
    /// `dist//assets`, or a part that starts with `.` (`.`, `..`,
    /// `.vite`): no embedded file's path has one.
    Part(String),
    /// `dist/*`: the folder is written out, as a file's path is; the
    /// pattern belongs in `embedFiles`.
    Pattern,
}

impl FolderProblem {
    /// Why `folder` isn't one, and what to write instead: the same words
    /// from `skate check`, for a literal, and as the program loads.
    pub fn describe(&self, folder: &str) -> (String, String) {
        let written = |fixed: &str| format!("write `folder = '{fixed}'`");
        let named = "write the folder the files' paths start with, such as `folder = 'dist'`";
        match self {
            FolderProblem::Empty => (
                "it's empty, and `addFiles` cuts the folder and a `/` from the front of each file's path".to_string(),
                "keep the files in a folder of the project, such as `dist`, and write `folder = 'dist'`".to_string(),
            ),
            FolderProblem::LeadingSlash => (
                "it starts with `/`, and a file's path doesn't".to_string(),
                written(folder.trim_start_matches('/')),
            ),
            FolderProblem::TrailingSlash => (
                "it ends with `/`".to_string(),
                written(folder.trim_end_matches('/')),
            ),
            FolderProblem::Pattern => (
                "it has `*`, and `folder` takes no pattern: the pattern goes in `embedFiles`"
                    .to_string(),
                named.to_string(),
            ),
            FolderProblem::Part(part) if part.is_empty() => {
                let parts: Vec<&str> = folder.split('/').filter(|p| !p.is_empty()).collect();
                ("it has an empty part, `//`".to_string(), written(&parts.join("/")))
            }
            FolderProblem::Part(part) => (
                format!("it has `{part}`, and no part of an embedded file's path starts with `.`"),
                format!("write the folder as the files' paths start, without `{part}`"),
            ),
        }
    }
}

/// Checks `addFiles`' folder.
pub fn check_folder(folder: &str) -> Result<(), FolderProblem> {
    if folder.is_empty() {
        return Err(FolderProblem::Empty);
    }
    if folder.starts_with('/') {
        return Err(FolderProblem::LeadingSlash);
    }
    if folder.ends_with('/') {
        return Err(FolderProblem::TrailingSlash);
    }
    if folder.contains('*') {
        return Err(FolderProblem::Pattern);
    }
    match folder
        .split('/')
        .find(|part| part.is_empty() || part.starts_with('.'))
    {
        Some(part) => Err(FolderProblem::Part(part.to_string())),
        None => Ok(()),
    }
}

/// Why `prefix` can't be `addFiles`' prefix, and what to write instead:
/// the same words from `skate check`, for a literal, and as the program
/// loads.
pub fn describe_prefix_problem(prefix: &str, problem: &PrefixProblem) -> (String, String) {
    let written = |fixed: &str| format!("write `'{fixed}'`");
    let fixed_segments =
        "write the prefix as fixed segments, such as `'/static'`, or `'/'` for the top of the site";
    match problem {
        PrefixProblem::Empty => (
            "it's empty".to_string(),
            "write `'/'` to serve the files at the top of the site".to_string(),
        ),
        PrefixProblem::NoLeadingSlash => (
            "it doesn't start with `/`".to_string(),
            written(&format!("/{prefix}")),
        ),
        PrefixProblem::TrailingSlash => {
            let trimmed = prefix.trim_end_matches('/');
            (
                "it ends with `/`".to_string(),
                written(if trimmed.is_empty() { "/" } else { trimmed }),
            )
        }
        PrefixProblem::Varying(at) => (
            format!(
                "it has `{}`, which matches more than one segment",
                &prefix[at.clone()]
            ),
            fixed_segments.to_string(),
        ),
        PrefixProblem::Invalid(error) => (error.message.clone(), fixed_segments.to_string()),
    }
}

/// The first character in `path` a route can't hold as it's written:
/// anything but ASCII letters and digits, `-`, `.`, `_`, `~`, and `/`,
/// the characters a URL path never has to escape and a route pattern
/// gives no meaning. Build tools write only these.
pub fn find_unusable_character(path: &str) -> Option<char> {
    path.chars()
        .find(|&c| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~' | '/')))
}

/// How many hex digits of a file's SHA-256 go in its hashed path: 48
/// bits, so two versions of one file share a path only by a chance a
/// site never meets.
pub const HASH_DIGITS: usize = 12;

/// What's wrong with the prefix `toHashedPath` puts before a file's
/// name: it must be `/`, or folders that start and end with `/`, each
/// written with the characters a route holds as they are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HashedPrefixProblem {
    Empty,
    NoLeadingSlash,
    /// `/fonts`: the name would run into the last folder.
    NoTrailingSlash,
    /// `/fonts//`, or a part that is `.` or `..`, which a browser
    /// removes from a path before it asks for it.
    Part(String),
    /// A character a path would have to escape, or a route gives a
    /// meaning: anything [`find_unusable_character`] finds.
    Character(char),
}

/// Why `toHashedPath` can't make a path: its prefix, or the file's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HashedPathProblem {
    Prefix(HashedPrefixProblem),
    /// The file's name has this character, which a route can't hold as
    /// it's written.
    Name(char),
    /// The file's name ends with `.`, so the hash would go before an
    /// empty extension (`notes.` as `notes.3d024a6cf3d4.`).
    NameEndsWithDot,
}

/// Checks the file's name `toHashedPath` makes a path from: only the
/// characters a route holds as written, and not ending with `.`.
pub fn check_hashed_name(name: &str) -> Result<(), HashedPathProblem> {
    if let Some(character) = find_unusable_character(name) {
        return Err(HashedPathProblem::Name(character));
    }
    if name.ends_with('.') {
        return Err(HashedPathProblem::NameEndsWithDot);
    }
    Ok(())
}

/// Checks `toHashedPath`'s prefix.
pub fn check_hashed_prefix(prefix: &str) -> Result<(), HashedPrefixProblem> {
    if prefix.is_empty() {
        return Err(HashedPrefixProblem::Empty);
    }
    if !prefix.starts_with('/') {
        return Err(HashedPrefixProblem::NoLeadingSlash);
    }
    if let Some(character) = find_unusable_character(prefix) {
        return Err(HashedPrefixProblem::Character(character));
    }
    if !prefix.ends_with('/') {
        return Err(HashedPrefixProblem::NoTrailingSlash);
    }
    if prefix == "/" {
        return Ok(());
    }
    match prefix[1..prefix.len() - 1]
        .split('/')
        .find(|part| part.is_empty() || *part == "." || *part == "..")
    {
        Some(part) => Err(HashedPrefixProblem::Part(part.to_string())),
        None => Ok(()),
    }
}

/// `name` with the first [`HASH_DIGITS`] lowercase hex digits of `hash`
/// before its last `.`, or after the whole name when it has none:
/// `site.css` is `site.3d024a6cf3d4.css`, `app.min.js` is
/// `app.min.3d024a6cf3d4.js`, and `LICENSE` is `LICENSE.3d024a6cf3d4`.
pub fn insert_hash(name: &str, hash: &[u8]) -> String {
    let digits: String = hash
        .iter()
        .take(HASH_DIGITS / 2)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    match name.rfind('.') {
        Some(at) => format!("{}.{digits}{}", &name[..at], &name[at..]),
        None => format!("{name}.{digits}"),
    }
}

/// The path `file.toHashedPath(prefix)` gives a file named `name` whose
/// SHA-256 is `hash`: the prefix, then the name with the hash in it.
pub fn make_hashed_path(
    prefix: &str,
    name: &str,
    hash: &[u8],
) -> Result<String, HashedPathProblem> {
    check_hashed_prefix(prefix).map_err(HashedPathProblem::Prefix)?;
    check_hashed_name(name)?;
    Ok(format!("{prefix}{}", insert_hash(name, hash)))
}

/// A character as a reader can find it: a space by name, any other
/// between backticks.
pub fn show_character(character: char) -> String {
    match character {
        ' ' => "a space".to_string(),
        '`' => "a backtick".to_string(),
        other => format!("`{other}`"),
    }
}

impl HashedPathProblem {
    /// The headline: what `toHashedPath` couldn't do, naming the prefix
    /// or the file.
    pub fn headline(&self, prefix: &str, name: &str) -> String {
        let (reason, _) = self.describe(prefix, name);
        match self {
            HashedPathProblem::Prefix(_) if prefix.is_empty() => {
                "`toHashedPath`'s prefix can't be empty".to_string()
            }
            HashedPathProblem::Prefix(_) => {
                format!("`toHashedPath` can't put a file under `{prefix}`: {reason}")
            }
            HashedPathProblem::Name(_) | HashedPathProblem::NameEndsWithDot => {
                format!("`toHashedPath` can't make a path for `{name}`: {reason}")
            }
        }
    }

    /// Why `toHashedPath` can't make a path, and what to do instead: the
    /// same words from `skate check`, for a literal prefix or a file it
    /// can trace, and as the program runs.
    pub fn describe(&self, prefix: &str, name: &str) -> (String, String) {
        let written = |fixed: &str| format!("write `'{fixed}'`");
        let folders = "write the folders the file is served under, such as `'/fonts/'`";
        match self {
            HashedPathProblem::Prefix(problem) => match problem {
                HashedPrefixProblem::Empty => (
                    "it's empty".to_string(),
                    "leave `prefix` out to serve the file at the top of the site".to_string(),
                ),
                HashedPrefixProblem::NoLeadingSlash => (
                    "it doesn't start with `/`".to_string(),
                    written(&format!("/{prefix}")),
                ),
                HashedPrefixProblem::NoTrailingSlash => (
                    "it doesn't end with `/`, so the file's name would run into its last part"
                        .to_string(),
                    written(&format!("{prefix}/")),
                ),
                HashedPrefixProblem::Part(part) if part.is_empty() => {
                    let parts: Vec<&str> = prefix.split('/').filter(|p| !p.is_empty()).collect();
                    (
                        "it has an empty part, `//`".to_string(),
                        written(&format!("/{}/", parts.join("/"))),
                    )
                }
                HashedPrefixProblem::Part(part) => (
                    format!("it has `{part}`, which a browser removes from a path"),
                    folders.to_string(),
                ),
                HashedPrefixProblem::Character(character) => (
                    format!(
                        "it has {}, which a path would have to escape or a route gives a meaning",
                        show_character(*character)
                    ),
                    format!(
                        "{folders}, with only ASCII letters and digits, `-`, `.`, `_`, `~`, and `/`"
                    ),
                ),
            },
            HashedPathProblem::Name(character) => {
                let renamed: String = name
                    .chars()
                    .map(|c| {
                        if find_unusable_character(&c.to_string()).is_some() {
                            '-'
                        } else {
                            c
                        }
                    })
                    .collect();
                (
                    format!(
                        "its name has {}, which a path would have to escape or a route gives a meaning",
                        show_character(*character)
                    ),
                    format!(
                        "rename the file with only ASCII letters and digits, `-`, `.`, `_`, and `~`, such as `{renamed}`"
                    ),
                )
            }
            HashedPathProblem::NameEndsWithDot => (
                "its name ends with `.`, so the hash would go before an empty extension"
                    .to_string(),
                format!(
                    "rename the file without the `.` at the end, such as `{}`",
                    name.trim_end_matches('.')
                ),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_prefix_is_a_slash_or_a_groups_prefix() {
        assert_eq!(check_files_prefix("/"), Ok(()));
        assert_eq!(check_files_prefix("/static"), Ok(()));
        assert_eq!(check_files_prefix("/static/js"), Ok(()));
        assert_eq!(check_files_prefix(""), Err(PrefixProblem::Empty));
        assert_eq!(check_files_prefix("//"), Err(PrefixProblem::TrailingSlash));
        assert_eq!(
            check_files_prefix("/static/"),
            Err(PrefixProblem::TrailingSlash)
        );
        assert_eq!(
            check_files_prefix("static"),
            Err(PrefixProblem::NoLeadingSlash)
        );
        assert_eq!(
            check_files_prefix("/:kind"),
            Err(PrefixProblem::Varying(1..6))
        );
    }

    #[test]
    fn a_folder_is_written_as_a_files_path_is() {
        assert_eq!(check_folder("dist"), Ok(()));
        assert_eq!(check_folder("dist/assets"), Ok(()));
        assert_eq!(check_folder("my site/out"), Ok(()));
        assert_eq!(check_folder(""), Err(FolderProblem::Empty));
        assert_eq!(check_folder("/dist"), Err(FolderProblem::LeadingSlash));
        assert_eq!(check_folder("dist/"), Err(FolderProblem::TrailingSlash));
        assert_eq!(check_folder("dist/*"), Err(FolderProblem::Pattern));
        assert_eq!(
            check_folder("dist//assets"),
            Err(FolderProblem::Part(String::new()))
        );
        assert_eq!(
            check_folder("dist/../secrets"),
            Err(FolderProblem::Part("..".to_string()))
        );
        assert_eq!(
            check_folder("dist/.vite"),
            Err(FolderProblem::Part(".vite".to_string()))
        );
    }

    #[test]
    fn a_route_holds_only_what_a_path_never_escapes() {
        assert_eq!(find_unusable_character("js/app.3f9a1c.js"), None);
        assert_eq!(find_unusable_character("Fonts/Inter-Bold_v2~x.woff2"), None);
        assert_eq!(find_unusable_character("read me.pdf"), Some(' '));
        assert_eq!(find_unusable_character("report(1).pdf"), Some('('));
        assert_eq!(find_unusable_character(":id.png"), Some(':'));
        assert_eq!(find_unusable_character("a*b.css"), Some('*'));
        assert_eq!(find_unusable_character("café.png"), Some('é'));
        assert_eq!(find_unusable_character("50%.png"), Some('%'));
        assert_eq!(find_unusable_character("a+b.js"), Some('+'));
    }

    // SHA-256 of "body { margin: 0; }\n", from `shasum -a 256`:
    // eac0e790573fb6424e6008c9f3a1bdf2…
    const HASH: [u8; 8] = [0xea, 0xc0, 0xe7, 0x90, 0x57, 0x3f, 0xb6, 0x42];

    #[test]
    fn a_hashed_name_has_twelve_digits_before_its_last_extension() {
        assert_eq!(insert_hash("site.css", &HASH), "site.eac0e790573f.css");
        assert_eq!(insert_hash("app.min.js", &HASH), "app.min.eac0e790573f.js");
        assert_eq!(insert_hash("LICENSE", &HASH), "LICENSE.eac0e790573f");
    }

    #[test]
    fn a_hashed_prefix_is_folders_between_slashes() {
        assert_eq!(check_hashed_prefix("/"), Ok(()));
        assert_eq!(check_hashed_prefix("/fonts/"), Ok(()));
        assert_eq!(check_hashed_prefix("/static/v2.1/"), Ok(()));
        assert_eq!(check_hashed_prefix(""), Err(HashedPrefixProblem::Empty));
        assert_eq!(
            check_hashed_prefix("fonts/"),
            Err(HashedPrefixProblem::NoLeadingSlash)
        );
        assert_eq!(
            check_hashed_prefix("/fonts"),
            Err(HashedPrefixProblem::NoTrailingSlash)
        );
        assert_eq!(
            check_hashed_prefix("//"),
            Err(HashedPrefixProblem::Part(String::new()))
        );
        assert_eq!(
            check_hashed_prefix("/a//b/"),
            Err(HashedPrefixProblem::Part(String::new()))
        );
        assert_eq!(
            check_hashed_prefix("/a/../"),
            Err(HashedPrefixProblem::Part("..".to_string()))
        );
        assert_eq!(
            check_hashed_prefix("/:kind/"),
            Err(HashedPrefixProblem::Character(':'))
        );
        assert_eq!(
            check_hashed_prefix("https://cdn.example/"),
            Err(HashedPrefixProblem::NoLeadingSlash)
        );
    }

    #[test]
    fn a_hashed_path_refuses_a_name_a_route_cant_hold() {
        assert_eq!(
            make_hashed_path("/fonts/", "Myna-Regular.woff2", &HASH),
            Ok("/fonts/Myna-Regular.eac0e790573f.woff2".to_string())
        );
        assert_eq!(
            make_hashed_path("/", "My Font.woff2", &HASH),
            Err(HashedPathProblem::Name(' '))
        );
        assert_eq!(
            make_hashed_path("/", "notes.", &HASH),
            Err(HashedPathProblem::NameEndsWithDot)
        );
        assert_eq!(
            make_hashed_path("/", "notes..txt", &HASH),
            Ok("/notes..eac0e790573f.txt".to_string())
        );
        assert_eq!(
            HashedPathProblem::NameEndsWithDot.describe("/", "notes.").1,
            "rename the file without the `.` at the end, such as `notes`"
        );
        let problem = HashedPathProblem::Name(' ');
        assert_eq!(
            problem.describe("/", "My Font.woff2").1,
            "rename the file with only ASCII letters and digits, `-`, `.`, `_`, and `~`, such as `My-Font.woff2`"
        );
    }
}
