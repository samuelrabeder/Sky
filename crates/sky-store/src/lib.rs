//! Persistent application settings, conversation history and token counts for Sky, stored
//! in SQLite.
//!
//! The crate has no UI or Tauri dependency. [`Store::open`] never fails: a
//! database that cannot be used is moved aside (or, as a last resort,
//! replaced by an in-memory one) and the problem is reported as a warning, so
//! a broken file never blocks startup. Secrets are never stored here.

pub mod conversations;
mod database;
mod db;
mod error;
mod permissions;
pub mod projects;
mod settings;
mod store;
mod usage;

pub use database::{migrate, now_secs, open_database, open_memory_database, Database};
pub use error::StoreError;
pub use permissions::{AUDIT_MAX_AGE_MS, AUDIT_MAX_ROWS};
pub use settings::{
    AppSettings, Language, ModelRef, ResourceProfile, ResourceSettings, SettingsPatch, Theme,
    VoiceLanguage, VoiceSettings, DEFAULT_HOTKEY, DEFAULT_PTT_HOTKEY, MAX_HOTKEY_LEN,
    MAX_MODEL_ID_LEN, MAX_PROVIDER_ID_LEN,
};
pub use store::{Opened, Store};
pub use usage::{
    DayUsage, ModelUsage, UsageLimit, UsageRecord, UsageReport, UsageTotals, MAX_MONTHLY_TOKENS,
    USAGE_MAX_AGE_DAYS, USAGE_REPORT_DAYS,
};

/// Highest schema version this build understands.
pub use db::{pre_migration_backup_path, purge_database_copies, SCHEMA_VERSION};
