//! What `addFiles` reads from its arguments before it adds a route per
//! file: the URL prefix the files go under, the folder cut from the
//! front of each file's path, and the characters a file's path may have
//! to become a route as it's written. The checker reads a literal
//! `prefix` and `folder` with these, and the runtime the rest.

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
                "it has `*`, and a folder is written out: the pattern goes in `embedFiles`"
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
/// anything but ASCII letters and digits, `-`, `.`, `_`, `~` and `/`,
/// the characters a URL path never has to escape and a route pattern
/// gives no meaning. Build tools write only these.
pub fn find_unusable_character(path: &str) -> Option<char> {
    path.chars()
        .find(|&c| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~' | '/')))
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
}
