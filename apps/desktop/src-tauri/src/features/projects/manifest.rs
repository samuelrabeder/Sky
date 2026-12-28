// Included by `mod.rs` and by `build.rs`; see `features/mod.rs`.
feature_manifest! {
    name: "projects",
    commands: [
        list_projects,
        create_project,
        update_project,
        delete_project,
        set_conversation_project,
        pick_project_folder,
    ],
    permissions: [],
}
