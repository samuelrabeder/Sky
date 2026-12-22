// Included by `mod.rs` and by `build.rs`; see `features/mod.rs`.
feature_manifest! {
    name: "memory",
    commands: [
        memory_overview, memory_configure, memory_list, memory_add, memory_update, memory_delete,
        memory_conflicts, memory_resolve_conflict, memory_delete_all, memory_export,
    ],
    permissions: [],
}
