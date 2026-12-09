//! The goofi updater, as a prototype: a signed manifest, version trees side by side, one pointer
//! that is replaced whole, and a trial start with a way back.
//!
//! The install root, per user:
//!
//! ```text
//! goofi[.exe]             the launcher: reads the pointer, starts a version, watches a trial
//! install.json            the receipt: who owns updates, the channel, the manifest URL
//! current                 one line: the version that last reported ready
//! previous                one line: the version before it, kept for the way back
//! next.json               the version to try at the next serve start, and the one to go back to
//! ready                   one line: the version on trial that serves, written by that version
//! update-error.json       why a version was abandoned, or why a commit could not be written
//! versions/<v>/           one immutable tree for each goofi version, with its `tree.json`
//! components/<name>-<v>/  the toolchain, uv and the interpreters, each with its own version
//! staging/                downloads and half-unpacked trees: never read by a start
//! run/                    one record and one held lock for each running session
//! update.lock             held by whoever downloads, stages, tries or sweeps
//! ```
//!
//! A directory under `versions/` or `components/` exists only after its files were checked
//! against its `tree.json` and it was renamed in whole. A pointer is written beside itself and
//! renamed in. So a process that dies at any instruction leaves a root that starts.
//!
//! A trial is decided from these records and from nothing a process remembers. The version on
//! trial writes `ready` when its server is bound, before its first answer. From that write on it
//! is kept: whoever holds the lock next makes it current (`update::settle`), and nothing
//! abandons it. Only a launcher that watched its own trial child end, or stay silent, without
//! that mark abandons a version. It writes its reason before it reads the mark a last time, and
//! the version reads that reason after it wrote the mark: a version that serves is never the one
//! that is removed. A launcher that dies decides nothing and counts nothing.

pub mod fault;
pub mod fetch;
pub mod layout;
pub mod manifest;
pub mod stage;
pub mod update;

pub use layout::{Refusal, Root};

/// The exit code with which a version asks its launcher to start again.
pub const RESTART: i32 = 75;

/// The launcher's protocol number: a manifest names the lowest one its version works with.
pub const LAUNCHER: u32 = 1;

/// The minisign public key that signs release manifests, compiled in. The file in this
/// prototype is a TEST key; its secret half is in `keys/release.key`.
pub const PUBLIC_KEY: &str = include_str!("../../../keys/release.pub");
