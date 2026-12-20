// Included by `mod.rs` and by `build.rs`; see `features/mod.rs`.
feature_manifest! {
    name: "updates",
    commands: [update_status, update_set_prefs, update_check, update_install, update_rollback],
    permissions: [],
}
