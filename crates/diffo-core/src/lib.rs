//! The trusted core of Diffo: the message format, the processes for each side,
//! the four-case table, comparison, shrinking, and findings.
//! See `docs/system-design.md`.

pub mod campaign;
pub mod checks;
pub mod classify;
pub mod config;
pub mod finding;
pub mod message;
pub mod process;
pub mod record;
pub mod shrink;
pub mod value;
