//! The Skate extension for Zed: starts `skate lsp` for `.sk8` files.
//!
//! The `skate` program is found through the `lsp.skate.binary.path`
//! setting, or else on `PATH`.

use zed_extension_api::{self as zed, LanguageServerId, Result, settings::LspSettings};

struct SkateExtension;

impl zed::Extension for SkateExtension {
    fn new() -> Self {
        SkateExtension
    }

    fn language_server_command(
        &mut self,
        _id: &LanguageServerId,
        worktree: &zed::Worktree,
    ) -> Result<zed::Command> {
        let binary = LspSettings::for_worktree("skate", worktree)
            .ok()
            .and_then(|settings| settings.binary);
        let command = binary
            .as_ref()
            .and_then(|binary| binary.path.clone())
            .or_else(|| worktree.which("skate"))
            .ok_or_else(|| {
                "couldn't find `skate` on PATH: run `make && sudo make install` in the Skate \
                 repository, or set `lsp.skate.binary.path` in Zed's settings"
                    .to_string()
            })?;
        let args = binary
            .and_then(|binary| binary.arguments)
            .unwrap_or_else(|| vec!["lsp".to_string()]);
        Ok(zed::Command {
            command,
            args,
            env: worktree.shell_env(),
        })
    }
}

zed::register_extension!(SkateExtension);
