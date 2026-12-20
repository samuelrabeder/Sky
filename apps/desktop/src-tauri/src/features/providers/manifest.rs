// Included by `mod.rs` and by `build.rs`; see `features/mod.rs`.
feature_manifest! {
    name: "providers",
    commands: [
        list_providers,
        list_provider_presets,
        add_provider,
        update_provider,
        set_api_key,
        remove_provider,
        discover_local_providers,
        provider_status,
        list_models,
    ],
    permissions: [],
}
