//! The four stages `skate check` runs, in this order: validate, lint, fix
//! and format. Each stage's work lives in its own crate; these files only
//! adapt it to the run. A stage takes what it needs as an argument, so
//! one can't run before a stage whose result it needs: lint and fix take
//! what validate produced, and that doesn't compile without validate
//! running first. Format needs only the texts, so it can move freely.
//! Taking a stage out means deleting its calls in `main.rs`.

pub mod fix;
pub mod format;
pub mod lint;
pub mod validate;
