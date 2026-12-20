//! Everything Sky needs around an update that does not depend on Tauri.
//!
//! * [`channel`]: stable, beta and nightly feeds and how their URLs are built.
//! * [`source`]: how this copy of Sky was installed, and therefore who may
//!   update it (Sky itself, or a package manager).
//! * [`snapshot`]: consistent copies of the user's data taken before an
//!   update, and restoring them.
//! * [`state`]: the persistent update state: chosen channel, opt-in for
//!   automatic checks, a pending update and crash-loop detection.
//! * [`lifecycle`]: the ordered update steps (snapshot, record, restore).
//! * [`portable`]: where a portable copy keeps its data.
//! * [`purge`]: removing chat history from the copies above when the user
//!   deletes it.
//! * [`verify`]: minisign verification of release files, independent of the
//!   updater plugin, for the release pipeline and for tests.
//!
//! The actual download and installation is done by `tauri-plugin-updater`
//! in the desktop shell; nothing in this crate touches the network.

pub mod channel;
pub mod lifecycle;
pub mod portable;
pub mod purge;
pub mod snapshot;
pub mod source;
pub mod state;
pub mod verify;

pub use channel::Channel;
pub use source::{InstallSource, UpdatePolicy};
