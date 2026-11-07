//! The files a run reads, and writes back under `--write`: their current
//! text, which the writing stages change in memory first.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use skate_semantics::Project;

pub struct Sources {
    /// The project the paths belong to, if any.
    pub project: Option<Project>,
    /// Each requested file's current text, by canonical path.
    pub texts: BTreeMap<PathBuf, String>,
    /// What each held when it was read, to know what changed.
    originals: BTreeMap<PathBuf, String>,
}

impl Sources {
    /// Reads the `.sk8` files under `paths`, which must all belong to the
    /// same project or to none.
    pub fn read(paths: &[PathBuf]) -> Result<Sources, String> {
        let project = find_project(paths)?;
        let mut texts = BTreeMap::new();
        for path in skate_cli::sk8_files(paths)? {
            let text = std::fs::read_to_string(&path)
                .map_err(|error| format!("couldn't read {}: {error}", path.display()))?;
            texts.insert(path.canonicalize().unwrap_or(path), text);
        }
        Ok(Sources {
            project,
            originals: texts.clone(),
            texts,
        })
    }

    /// The texts as an editor's overlays would be: what to load instead of
    /// what's on disk.
    pub fn overlays(&self) -> HashMap<PathBuf, String> {
        self.texts
            .iter()
            .map(|(path, text)| (path.clone(), text.clone()))
            .collect()
    }

    /// Writes every file whose text changed; returns how many it wrote.
    pub fn save(&self) -> Result<usize, String> {
        let mut written = 0;
        for (path, text) in &self.texts {
            if self.originals.get(path) != Some(text) {
                std::fs::write(path, text)
                    .map_err(|error| format!("couldn't write {}: {error}", path.display()))?;
                written += 1;
            }
        }
        Ok(written)
    }
}

/// The project the paths belong to, if any. All paths must belong to the
/// same project (or none).
fn find_project(paths: &[PathBuf]) -> Result<Option<Project>, String> {
    let mut found: Option<Project> = None;
    for (i, path) in paths.iter().enumerate() {
        let project = Project::discover(path)?;
        let same = match (&found, &project) {
            (Some(a), Some(b)) => a.root == b.root,
            (None, None) => true,
            _ => false,
        };
        if i > 0 && !same {
            return Err(
                "these paths belong to different projects; check each project separately".into(),
            );
        }
        found = project;
    }
    Ok(found)
}
