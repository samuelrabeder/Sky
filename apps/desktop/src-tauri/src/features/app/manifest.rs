// Included by `mod.rs` and by `build.rs`; see `features/mod.rs`.
feature_manifest! {
    name: "app",
    commands: [app_info],
    permissions: [
        "core:window:allow-hide",
        "core:window:allow-start-dragging",
        // The app event bus (`events.rs`): listening only, no emitting.
        "core:event:allow-listen",
        "core:event:allow-unlisten",
    ],
}
