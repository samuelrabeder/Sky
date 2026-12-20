// Included by `mod.rs` and by `build.rs`; see `features/mod.rs`.
feature_manifest! {
    name: "permissions",
    commands: [
        watch_permission_prompts,
        permission_overview,
        resolve_permission_prompt,
        set_permission,
        revoke_permission,
        revoke_all_permissions,
        reset_permissions,
        permission_audit,
        clear_permission_audit,
        emergency_stop,
        resume_permissions,
    ],
    permissions: [],
}
