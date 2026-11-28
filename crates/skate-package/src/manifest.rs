//! Changing `[dependencies]` in a project's `skate.toml` as text, so the
//! rest of the file (its comments, its order, its layout) stays as its
//! author wrote it.

/// The entry for `name`, as one line: `source` is what it comes from,
/// `git = '…', version = '…'` or `path = '…'`.
pub fn entry(name: &str, source: &str, allow: &[String]) -> String {
    let mut line = format!("'{name}' = {{ {source}");
    if !allow.is_empty() {
        let list = allow
            .iter()
            .map(|a| format!("'{a}'"))
            .collect::<Vec<_>>()
            .join(", ");
        line.push_str(&format!(", allow = [{list}]"));
    }
    line.push_str(" }");
    line
}

/// `text` with `name`'s entry set to `line`: replaced where it is, or
/// added at the end of `[dependencies]`, which is created at the end of
/// the file when there's none.
pub fn set(text: &str, name: &str, line: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let (start, end) = match section(&lines) {
        Some(range) => range,
        None => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push("[dependencies]".to_string());
            let at = lines.len();
            (at, at)
        }
    };
    match (start..end).find(|&i| is_entry(&lines[i], name)) {
        Some(i) => lines[i] = line.to_string(),
        None => {
            // After the section's last entry, before any blank lines.
            let mut at = end;
            while at > start && lines[at - 1].trim().is_empty() {
                at -= 1;
            }
            lines.insert(at, line.to_string());
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// `text` without `name`'s entry.
pub fn remove(text: &str, name: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let Some((start, end)) = section(&lines.iter().map(|l| l.to_string()).collect::<Vec<_>>())
    else {
        return text.to_string();
    };
    let kept: Vec<&str> = lines
        .iter()
        .enumerate()
        .filter(|(i, line)| !((start..end).contains(i) && is_entry(line, name)))
        .map(|(_, line)| *line)
        .collect();
    let mut out = kept.join("\n");
    out.push('\n');
    out
}

/// The lines of `[dependencies]`'s body: after its heading, up to the
/// next heading or the end.
fn section(lines: &[String]) -> Option<(usize, usize)> {
    let heading = lines.iter().position(|l| l.trim() == "[dependencies]")?;
    let end = lines[heading + 1..]
        .iter()
        .position(|l| l.trim_start().starts_with('['))
        .map(|offset| heading + 1 + offset)
        .unwrap_or(lines.len());
    Some((heading + 1, end))
}

fn is_entry(line: &str, name: &str) -> bool {
    let trimmed = line.trim_start();
    [format!("'{name}'"), format!("\"{name}\"")]
        .iter()
        .any(|key| {
            trimmed
                .strip_prefix(key.as_str())
                .is_some_and(|rest| rest.trim_start().starts_with('='))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Adding keeps the file's other lines, comments included; adding again
    /// replaces the entry in place; removing leaves the rest.
    #[test]
    fn dependencies_are_edited_in_place() {
        let text = format!(
            "# My app.\n[project]\nskate = '{}'\nsource = 'src'\n\n[dependencies]\n'@acme.tax' = {{ git = 'https://t', version = '1.0.0' }}\n\n[packages]\nminimumReleaseAge = '7d'\n",
            skate_config::read_current_minor()
        );
        let added = set(
            &text,
            "@acme.billing",
            "'@acme.billing' = { git = 'https://b', version = '1.4.0' }",
        );
        assert_eq!(
            added,
            format!(
                "# My app.\n[project]\nskate = '{}'\nsource = 'src'\n\n[dependencies]\n'@acme.tax' = {{ git = 'https://t', version = '1.0.0' }}\n'@acme.billing' = {{ git = 'https://b', version = '1.4.0' }}\n\n[packages]\nminimumReleaseAge = '7d'\n",
                skate_config::read_current_minor()
            )
        );
        let replaced = set(
            &added,
            "@acme.tax",
            "'@acme.tax' = { git = 'https://t', version = '1.1.0' }",
        );
        assert!(
            replaced.contains(
                "'@acme.tax' = { git = 'https://t', version = '1.1.0' }\n'@acme.billing'"
            )
        );
        let removed = remove(&replaced, "@acme.tax");
        assert!(!removed.contains("@acme.tax"));
        assert!(removed.contains("# My app."));
        let fresh = set(
            &format!(
                "[project]\nskate = '{}'\nsource = 'src'\n",
                skate_config::read_current_minor()
            ),
            "@acme.tax",
            "'@acme.tax' = { git = 'https://t', version = '1.0.0' }",
        );
        assert_eq!(
            fresh,
            format!(
                "[project]\nskate = '{}'\nsource = 'src'\n\n[dependencies]\n'@acme.tax' = {{ git = 'https://t', version = '1.0.0' }}\n",
                skate_config::read_current_minor()
            )
        );
    }
}
