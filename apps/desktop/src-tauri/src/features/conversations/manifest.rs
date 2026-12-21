// Included by `mod.rs` and by `build.rs`; see `features/mod.rs`.
feature_manifest! {
    name: "conversations",
    commands: [
        list_conversations,
        create_conversation,
        get_conversation,
        get_message_images,
        append_message,
        update_message,
        set_active_leaf,
        rename_conversation,
        set_auto_title,
        set_pinned,
        set_context_summary,
        update_conversation_model,
        delete_conversation,
        delete_all_conversations,
        search_conversations,
        export_conversation,
    ],
    permissions: [],
}
