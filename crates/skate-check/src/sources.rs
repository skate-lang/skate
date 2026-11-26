//! The files a run reads, and writes back under `--write`: their current
//! text, which the writing stages change in memory first.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use skate_config::SkateVersion;
use skate_semantics::Project;

pub struct Sources {
    /// The `skate.toml` of the project the paths belong to, if any: its
    /// text, which fixes change in memory like a file's.
    pub config: Option<ConfigFile>,
    /// Each requested file's current text, by canonical path.
    pub texts: BTreeMap<PathBuf, String>,
    /// What each held when it was read, to know what changed.
    originals: BTreeMap<PathBuf, String>,
}

impl Sources {
    /// Reads the `.sk8` files under `paths`, which must all belong to the
    /// same project or to none.
    pub fn read(paths: &[PathBuf]) -> Result<Sources, String> {
        let config = match find_config(paths)? {
            Some(path) => {
                let text = std::fs::read_to_string(&path)
                    .map_err(|error| format!("couldn't read {}: {error}", path.display()))?;
                Some(ConfigFile {
                    path,
                    original: text.clone(),
                    text,
                })
            }
            None => None,
        };
        // The project's own files are those under its source folder.
        let source = config.as_ref().map(|config| {
            let settings = skate_config::read_text(&config.text).config;
            let folder = config.path.parent().unwrap_or(std::path::Path::new("."));
            folder.join(settings.project.source)
        });
        let mut texts = BTreeMap::new();
        for path in skate_cli::sk8_files(paths, source.as_deref())? {
            let text = std::fs::read_to_string(&path)
                .map_err(|error| format!("couldn't read {}: {error}", path.display()))?;
            texts.insert(path.canonicalize().unwrap_or(path), text);
        }
        Ok(Sources {
            config,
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

    /// The project, read from `skate.toml` as it stands in memory, or why
    /// there's none to check.
    pub fn project(&self) -> Result<Found, String> {
        let Some(config) = &self.config else {
            return Ok(Found::None);
        };
        let mut files = skate_diagnostics::Files::new();
        let file = files.add(skate_config::FILE_NAME, config.text.clone());
        let (settings, problems) = skate_config::parse(&config.text, file);
        if problems
            .iter()
            .any(|d| skate_config::REFUSALS.contains(&d.code.as_str()))
        {
            return Ok(Found::Refused);
        }
        // A path dependency that can't be read is reported against this
        // `skate.toml`'s line, before any code is: the program can't be
        // put together without it.
        if settings.dependencies.iter().any(|d| d.path().is_some()) {
            let root = match config.path.parent() {
                Some(folder) if !folder.as_os_str().is_empty() => folder.to_path_buf(),
                _ => PathBuf::from("."),
            };
            let (_, unread) = skate_lock::read_path_libraries(&root, &settings, &mut files);
            if unread
                .iter()
                .any(|d| d.level == skate_diagnostics::Level::Error)
            {
                let mut diagnostics = problems;
                diagnostics.extend(unread);
                return Ok(Found::Unreadable {
                    files,
                    config: file,
                    diagnostics,
                });
            }
        }
        Project::from_settings(&config.path, &settings).map(Found::Project)
    }

    /// The Skate version `skate.toml` named when it was read and the one
    /// it names now, when a fix moved it from one to the other.
    pub fn moved_skate(&self) -> Option<(SkateVersion, SkateVersion)> {
        let config = self.config.as_ref()?;
        let ((before, refused), (after, still_refused)) =
            (named_skate(&config.original), named_skate(&config.text));
        (refused && !still_refused).then_some((before, after))
    }

    /// Writes every file whose text changed; returns how many it wrote.
    pub fn save(&self) -> Result<usize, String> {
        let mut written = 0;
        if let Some(config) = &self.config
            && config.text != config.original
        {
            std::fs::write(&config.path, &config.text)
                .map_err(|error| format!("couldn't write {}: {error}", config.path.display()))?;
            written += 1;
        }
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

/// The Skate version a `skate.toml` names, and whether this Skate
/// refuses it as another version (E0717, which needs a version written
/// and readable: without one, `parse` answers this Skate's own).
fn named_skate(text: &str) -> (SkateVersion, bool) {
    let mut files = skate_diagnostics::Files::new();
    let file = files.add(skate_config::FILE_NAME, text.to_string());
    let (settings, problems) = skate_config::parse(text, file);
    let refused = problems.iter().any(|d| d.code == "E0717");
    (settings.project.skate, refused)
}

/// A project's `skate.toml`, held while the run changes it.
pub struct ConfigFile {
    pub path: PathBuf,
    pub text: String,
    original: String,
}

/// What a run checks the files as part of.
pub enum Found {
    Project(Project),
    /// A project this Skate can't run (another version, or none named):
    /// only its settings are checked, so the fix can reach them.
    Refused,
    /// A project one of whose path dependencies can't be read: its
    /// settings' problems and those, with the files they're in.
    Unreadable {
        files: skate_diagnostics::Files,
        config: skate_diagnostics::FileId,
        diagnostics: Vec<skate_diagnostics::Diagnostic>,
    },
    None,
}

/// The `skate.toml` the paths belong to, if any. All paths must belong to
/// the same project (or none).
fn find_config(paths: &[PathBuf]) -> Result<Option<PathBuf>, String> {
    let mut found: Option<PathBuf> = None;
    for (i, path) in paths.iter().enumerate() {
        let config = Project::find_config(path)?;
        if i > 0 && config != found {
            return Err(
                "these paths belong to different projects; check each project separately".into(),
            );
        }
        found = config;
    }
    Ok(found)
}
