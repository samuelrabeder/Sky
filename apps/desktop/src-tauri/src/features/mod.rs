//! Feature modules: every IPC command belongs to exactly one feature.
//!
//! A feature `x` is a directory `src/features/x/` with
//! - `manifest.rs`: one `feature_manifest!` call naming its commands and the
//!   extra Tauri permissions it needs (read by `build.rs` too);
//! - `mod.rs`: the `#[tauri::command]` functions, `include!("manifest.rs")`
//!   and `pub const FEATURE: Feature`, optionally with a setup hook.
//!
//! Registering a feature takes one entry in three places, which only
//! aggregate:
//! - `register_features!` below (invoke handler and setup hooks);
//! - `features!` in `build.rs` (app manifest and the generated permission
//!   set `feature-x`);
//! - `"feature-x"` in `capabilities/default.json`.
//!
//! A unit test checks that the three lists agree. Adding a command to an
//! existing feature only touches that feature's files.

#[cfg_attr(not(test), allow(dead_code))] // `build.rs` uses the rest.
mod manifest;

use std::error::Error;

use serde::Serialize;
use sky_providers::ProviderError;
use tauri::ipc::Invoke;
use tauri::{AppHandle, Manager, Wry};

pub use manifest::FeatureManifest;

use crate::state::AppState;

/// A feature's invoke handler, built by `tauri::generate_handler!`.
pub type Handler = Box<dyn Fn(Invoke<Wry>) -> bool + Send + Sync>;

/// A feature's setup hook. Hooks run once during app setup, after the
/// shared state is managed, in registration order.
pub type SetupHook = fn(&AppHandle) -> Result<(), Box<dyn Error>>;

/// Everything a feature contributes to the app.
pub struct Feature {
    pub manifest: FeatureManifest,
    pub handler: fn() -> Handler,
    pub setup: Option<SetupHook>,
}

/// Declares a feature's manifest and invoke handler. Used once per feature,
/// in its `manifest.rs`, which its `mod.rs` includes; the command functions
/// must be defined in that `mod.rs`. `build.rs` has its own definition that
/// only produces the manifest.
macro_rules! feature_manifest {
    (
        name: $name:literal,
        commands: [$($command:ident),* $(,)?],
        permissions: [$($permission:literal),* $(,)?] $(,)?
    ) => {
        pub const MANIFEST: $crate::features::FeatureManifest = $crate::features::FeatureManifest {
            name: $name,
            commands: &[$(stringify!($command)),*],
            permissions: &[$($permission),*],
        };

        pub fn handler() -> $crate::features::Handler {
            Box::new(tauri::generate_handler![$($command),*])
        }
    };
}

/// Declares the feature modules and lists them in [`FEATURES`]. The order is
/// the order of the setup hooks.
macro_rules! register_features {
    ($($name:ident),+ $(,)?) => {
        $(pub(crate) mod $name;)+

        /// Every feature, in setup order.
        pub const FEATURES: &[Feature] = &[$($name::FEATURE),+];
    };
}

// `app` first: its setup creates the tray, which later hooks and the
// autostart check in `lib.rs` rely on.
register_features!(
    app,
    providers,
    chat,
    models,
    settings,
    files,
    resources,
    permissions,
    updates,
    conversations,
    projects,
    dot,
    voice,
    memory,
    usage,
    mcp,
    folders
);

/// Index of the feature in `features` that owns `command`.
fn route(features: &[FeatureManifest], command: &str) -> Option<usize> {
    features.iter().position(|f| f.commands.contains(&command))
}

/// One invoke handler for the app: picks the feature that owns the command
/// and passes the call to that feature's generated handler. Unknown
/// commands are rejected like Tauri's own handler does (`false`).
pub fn invoke_handler() -> impl Fn(Invoke<Wry>) -> bool + Send + Sync + 'static {
    let manifests: Vec<FeatureManifest> = FEATURES.iter().map(|f| f.manifest).collect();
    let handlers: Vec<Handler> = FEATURES.iter().map(|f| (f.handler)()).collect();
    move |invoke| match route(&manifests, invoke.message.command()) {
        Some(i) => handlers[i](invoke),
        None => false,
    }
}

/// Runs the setup hooks in registration order. A failing hook stops the
/// app from starting.
pub fn setup(app: &AppHandle) -> Result<(), Box<dyn Error>> {
    for feature in FEATURES {
        if let Some(hook) = feature.setup {
            tracing::debug!(feature = feature.manifest.name, "running setup hook");
            hook(app)?;
        }
    }
    Ok(())
}

// Helpers shared by several features.

/// How a streamed operation (a chat or a model download) ended.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ChatOutcome {
    Completed,
    Cancelled,
}

/// Runs configuration work off the async runtime: the OS credential store,
/// the database and file writes are blocking calls. A failed background
/// task becomes a `config` error, as before.
pub async fn blocking<T: Send + 'static, E: From<ProviderError> + Send + 'static>(
    app: &AppHandle,
    f: impl FnOnce(&AppState) -> Result<T, E> + Send + 'static,
) -> Result<T, E> {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || f(&app.state::<AppState>()))
        .await
        .map_err(|e| ProviderError::Config(format!("background task failed: {e}")))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifests() -> Vec<FeatureManifest> {
        FEATURES.iter().map(|f| f.manifest).collect()
    }

    fn sorted<T: Ord>(mut v: Vec<T>) -> Vec<T> {
        v.sort();
        v
    }

    #[test]
    fn manifests_are_valid_and_disjoint() {
        manifest::validate_all(&manifests()).unwrap();
    }

    #[test]
    fn validation_rejects_bad_names_and_duplicates() {
        let ok = FeatureManifest {
            name: "x",
            commands: &["do_it"],
            permissions: &["core:window:allow-hide"],
        };
        ok.validate().unwrap();
        for bad in [
            FeatureManifest { name: "X", ..ok },
            FeatureManifest { name: "a-b", ..ok },
            FeatureManifest {
                commands: &["do-it"],
                ..ok
            },
            FeatureManifest {
                commands: &["do\"it"],
                ..ok
            },
            FeatureManifest {
                permissions: &["allow-x"],
                ..ok
            },
            FeatureManifest {
                permissions: &["core:x\"y"],
                ..ok
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
        let other = FeatureManifest { name: "y", ..ok };
        assert!(manifest::validate_all(&[ok, other])
            .unwrap_err()
            .contains("do_it"));
        assert!(manifest::validate_all(&[ok, ok])
            .unwrap_err()
            .contains("twice"));
    }

    #[test]
    fn commands_route_to_their_feature() {
        let manifests = manifests();
        for (i, feature) in manifests.iter().enumerate() {
            for command in feature.commands {
                assert_eq!(route(&manifests, command), Some(i), "{command}");
            }
        }
        assert_eq!(route(&manifests, "no_such_command"), None);
        assert_eq!(route(&manifests, ""), None);
    }

    /// The commands the frontend relies on keep their names.
    #[test]
    fn existing_command_names_are_kept() {
        let all = sorted(
            manifests()
                .iter()
                .flat_map(|f| f.commands.iter().copied())
                .collect(),
        );
        let expected = sorted(vec![
            "list_providers",
            "list_provider_presets",
            "add_provider",
            "update_provider",
            "set_api_key",
            "remove_provider",
            "discover_local_providers",
            "provider_status",
            "list_models",
            "chat",
            "cancel_chat",
            "app_info",
            "get_settings",
            "update_settings",
            "reset_settings",
            "model_details",
            "pull_model",
            "cancel_pull",
            "delete_model",
            "save_text_file",
            "list_conversations",
            "create_conversation",
            "get_conversation",
            "append_message",
            "update_message",
            "set_active_leaf",
            "rename_conversation",
            "set_auto_title",
            "set_pinned",
            "set_context_summary",
            "update_conversation_model",
            "delete_conversation",
            "delete_all_conversations",
            "search_conversations",
            "export_conversation",
            "get_message_images",
            "list_projects",
            "create_project",
            "update_project",
            "delete_project",
            "set_conversation_project",
            "pick_project_folder",
            "resource_status",
            "model_plan",
            "steer_chat",
            "unload_model",
            "watch_permission_prompts",
            "permission_overview",
            "resolve_permission_prompt",
            "set_permission",
            "revoke_permission",
            "revoke_all_permissions",
            "reset_permissions",
            "permission_audit",
            "clear_permission_audit",
            "emergency_stop",
            "resume_permissions",
            "update_status",
            "update_set_prefs",
            "update_check",
            "update_install",
            "update_rollback",
            "dot_set_state",
            "dot_state",
            "dot_activate",
            "voice_status",
            "voice_toggle",
            "voice_cancel",
            "voice_check_hotkey",
            "voice_model_status",
            "voice_model_install",
            "voice_model_cancel",
            "voice_model_remove",
            "memory_overview",
            "memory_configure",
            "memory_list",
            "memory_add",
            "memory_update",
            "memory_delete",
            "memory_conflicts",
            "memory_resolve_conflict",
            "memory_delete_all",
            "memory_export",
            "usage_report",
            "set_usage_limit",
            "clear_usage",
            "provider_limits",
            "provider_account",
            "mcp_servers",
            "mcp_add",
            "mcp_remove",
            "mcp_start",
            "mcp_stop",
            "folder_open",
            "folder_tasks",
            "folder_close",
            "folder_undo",
            "folder_forget",
            "folder_grant",
        ]);
        assert_eq!(all, expected);
    }

    /// `register_features!`, `features!` in `build.rs` and the capability
    /// file list the same features, and the capability grants nothing else.
    #[test]
    fn registration_lists_agree() {
        let registered = sorted(manifests().iter().map(|f| f.name.to_owned()).collect());

        let build = include_str!("../../build.rs");
        let list = build
            .split("\nfeatures!(")
            .nth(1)
            .and_then(|r| r.split(')').next())
            .expect("features!(...) in build.rs");
        let built = sorted(
            list.split(',')
                .map(|n| n.trim().to_owned())
                .filter(|n| !n.is_empty())
                .collect(),
        );
        assert_eq!(registered, built, "register_features! vs build.rs");

        let caps: serde_json::Value =
            serde_json::from_str(include_str!("../../capabilities/default.json")).unwrap();
        let granted = sorted(
            caps["permissions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| p.as_str().unwrap().to_owned())
                .collect(),
        );
        let sets = sorted(
            manifests()
                .iter()
                .map(FeatureManifest::set_identifier)
                .collect(),
        );
        assert_eq!(granted, sets, "capabilities/default.json vs features");
    }

    /// The Dot window (V6-3) gets exactly its two read/activate commands and
    /// event listening: no settings, chat, files or window control.
    #[test]
    fn the_dot_capability_grants_only_what_the_dot_needs() {
        let caps: serde_json::Value =
            serde_json::from_str(include_str!("../../capabilities/dot.json")).unwrap();
        assert_eq!(caps["windows"], serde_json::json!(["dot"]));
        assert_eq!(
            caps["permissions"],
            serde_json::json!([
                "allow-dot-state",
                "allow-dot-activate",
                "core:event:allow-listen",
                "core:event:allow-unlisten"
            ])
        );
        let main: serde_json::Value =
            serde_json::from_str(include_str!("../../capabilities/default.json")).unwrap();
        assert_eq!(main["windows"], serde_json::json!(["main"]));
    }

    /// `build.rs` wrote the permission set of every feature, and the set
    /// keeps the permission identifiers the ACL used before.
    #[test]
    fn generated_permission_sets_match_the_manifests() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("permissions/autogenerated/features");
        for feature in manifests() {
            let path = dir.join(format!("{}.toml", feature.name));
            let written = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert_eq!(written, feature.permission_set_toml(), "{}", feature.name);
        }
        let files = std::fs::read_dir(&dir).unwrap().count();
        assert_eq!(files, FEATURES.len(), "stale files in {}", dir.display());
    }

    #[test]
    fn permission_set_format() {
        let feature = FeatureManifest {
            name: "files",
            commands: &["save_text_file"],
            permissions: &["core:event:allow-listen"],
        };
        assert_eq!(
            feature.set_permissions(),
            ["allow-save-text-file", "core:event:allow-listen"]
        );
        assert_eq!(
            feature.permission_set_toml(),
            "# Generated by build.rs from src/features/files/manifest.rs. Do not edit.\n\n\
             [[set]]\n\
             identifier = \"feature-files\"\n\
             description = \"Everything the main window needs for the files feature.\"\n\
             permissions = [\n  \"allow-save-text-file\",\n  \"core:event:allow-listen\",\n]\n"
        );
    }

    #[test]
    fn chat_outcome_serialises_camel_case() {
        assert_eq!(
            serde_json::to_value(ChatOutcome::Completed).unwrap(),
            serde_json::json!("completed")
        );
        assert_eq!(
            serde_json::to_value(ChatOutcome::Cancelled).unwrap(),
            serde_json::json!("cancelled")
        );
    }
}
