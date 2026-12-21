// Included by `mod.rs` and by `build.rs`; see `features/mod.rs`.
//
// `dot_set_state` is for the main window (it knows what Sky is doing). The Dot window has its own
// capability (`capabilities/dot.json`) with `dot_state` and `dot_activate` only.
feature_manifest! {
    name: "dot",
    commands: [dot_set_state, dot_state, dot_activate],
    permissions: [],
}
