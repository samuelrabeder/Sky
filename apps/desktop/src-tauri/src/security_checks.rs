//! Tripwires: tests that fail when a change weakens a security property the
//! design relies on. Each failure should lead to a review, not to editing the
//! list. See `docs/security/SECURITY_REVIEW.md`.

use std::path::{Path, PathBuf};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("workspace root")
}

fn rust_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("readable source dir") {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            if !path.ends_with("target") && !path.ends_with("tests") {
                rust_sources(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// Production code of every crate: the part of each file before its
/// `#[cfg(test)]` module.
fn production_sources() -> Vec<(PathBuf, String)> {
    let root = workspace_root();
    let mut files = Vec::new();
    rust_sources(&root.join("crates"), &mut files);
    rust_sources(&root.join("apps/desktop/src-tauri/src"), &mut files);
    files
        .into_iter()
        .filter(|p| !p.ends_with("security_checks.rs") && !p.to_string_lossy().contains("/tests"))
        .map(|p| {
            let text = std::fs::read_to_string(&p).expect("readable source");
            let prod = text
                .split("#[cfg(test)]\nmod tests")
                .next()
                .unwrap_or_default()
                .to_owned();
            (p, prod)
        })
        .collect()
}

#[test]
fn log_lines_never_interpolate_secrets_or_content() {
    const SENSITIVE: &[&str] = &[
        "key",
        "api_key",
        "secret",
        "token",
        "password",
        "prompt",
        "content",
        "message",
        "messages",
        "text",
        "body",
        "request",
        "summary",
        "transcript",
        "screenshot",
    ];
    // Reviewed exceptions (file, marker in the line). The panic hook logs
    // the panic message, which can carry data; `logging.rs` redacts every
    // record as a whole before it is written (security review, 2026-12-20).
    const REVIEWED: &[(&str, &str)] = &[("logging.rs", "target: \"sky::panic\"")];
    let mut offenders = Vec::new();
    for (path, text) in production_sources() {
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if REVIEWED
                .iter()
                .any(|(file, marker)| path.ends_with(file) && line.contains(marker))
            {
                continue;
            }
            let logs = ["eprintln!(", "println!(", "dbg!(", "log::", "tracing::"]
                .iter()
                .any(|m| line.contains(m));
            if !logs {
                continue;
            }
            for name in SENSITIVE {
                // `{name}` or `{name:?}` or `, name)` as a direct argument.
                let inline = format!("{{{name}}}");
                let debug = format!("{{{name}:?}}");
                let arg = format!(", {name})");
                if line.contains(&inline) || line.contains(&debug) || line.contains(&arg) {
                    offenders.push(format!("{}:{}: {line}", path.display(), n + 1));
                }
            }
            if line.contains("dbg!(") {
                offenders.push(format!(
                    "{}:{}: dbg! in production code",
                    path.display(),
                    n + 1
                ));
            }
        }
    }
    assert!(offenders.is_empty(), "{offenders:#?}");
}

#[test]
fn only_reviewed_tauri_plugins_are_used() {
    let manifest = include_str!("../Cargo.toml");
    let mut plugins: Vec<&str> = manifest
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|name| name.starts_with("tauri-plugin-"))
        .collect();
    plugins.sort_unstable();
    // A plugin that adds file, shell, HTTP, opener or updater access needs a
    // security review and an ADR before it is added here. `dialog` was
    // reviewed on 2026-12-20: driven from Rust only (`files.rs`), the
    // webview has no dialog permission.
    assert_eq!(
        plugins,
        [
            "tauri-plugin-autostart",
            "tauri-plugin-dialog",
            "tauri-plugin-global-shortcut",
            "tauri-plugin-single-instance",
            // Reviewed 2026-12-20 (SECURITY_REVIEW R-06): registered only in
            // builds that carry a feed and signing key, https feeds,
            // signed versions, Rust-only (no `updater:` permission, checked
            // below). Key custody is reviewed before the first release.
            "tauri-plugin-updater",
        ]
    );
}

#[test]
fn release_builds_do_not_enable_devtools_or_unsafe_features() {
    let manifest = include_str!("../Cargo.toml");
    let tauri_line = manifest
        .lines()
        .find(|l| l.trim_start().starts_with("tauri = "))
        .expect("tauri dependency");
    for feature in ["devtools", "dangerous", "unsafe", "macos-private-api"] {
        assert!(!tauri_line.contains(feature), "{tauri_line}");
    }
    let conf: serde_json::Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json");
    let security = &conf["app"]["security"];
    assert!(security["dangerousDisableAssetCspModification"].is_null());
    assert!(security["freezePrototype"].is_null() || security["freezePrototype"] == true);
    assert!(conf["app"]["withGlobalTauri"].is_null() || conf["app"]["withGlobalTauri"] == false);
}

#[test]
fn reqwest_keeps_rustls_and_no_native_tls_or_insecure_options() {
    let workspace = std::fs::read_to_string(workspace_root().join("Cargo.toml")).unwrap();
    let reqwest = workspace
        .lines()
        .find(|l| l.starts_with("reqwest"))
        .expect("reqwest in workspace dependencies");
    assert!(reqwest.contains("default-features = false"), "{reqwest}");
    assert!(reqwest.contains("rustls"), "{reqwest}");
    for (path, text) in production_sources() {
        for forbidden in [
            "danger_accept_invalid_certs",
            "danger_accept_invalid_hostnames",
            "tls_built_in_root_certs(false)",
        ] {
            assert!(!text.contains(forbidden), "{}: {forbidden}", path.display());
        }
    }
}

#[test]
fn http_clients_never_follow_redirects() {
    let http =
        std::fs::read_to_string(workspace_root().join("crates/sky-providers/src/http.rs")).unwrap();
    assert!(http.contains("redirect::Policy::none()"));
    // The app's clients come from `http::build_client`. A standalone tool
    // (the `sky-bench` CLI) may build its own client, but only one that
    // refuses redirects too.
    let builders = production_sources()
        .into_iter()
        .filter(|(_, t)| t.contains("reqwest::Client::builder()") || t.contains("Client::new()"))
        .filter(|(p, t)| {
            p.file_name().is_some_and(|n| n != "http.rs")
                && !(p.components().any(|c| c.as_os_str() == "sky-bench")
                    && t.contains("redirect::Policy::none()")
                    && !t.contains("Client::new()"))
        })
        .map(|(p, _)| p.display().to_string())
        .collect::<Vec<_>>();
    assert!(
        builders.is_empty(),
        "every HTTP client must come from http::build_client: {builders:?}"
    );
}

#[test]
fn the_webview_has_no_updater_permission() {
    let capabilities = include_str!("../capabilities/default.json");
    assert!(
        !capabilities.contains("updater:"),
        "the webview must reach the updater only through Sky's update commands"
    );
}

/// V6-8: a chat goes to exactly the provider the window named. The chat
/// feature looks that one provider up and never looks at the others, so a
/// failing provider cannot hand the request to another one (local or cloud).
#[test]
fn chat_requests_never_fall_back_to_another_provider() {
    let chat = include_str!("features/chat/mod.rs");
    let code = chat.split("#[cfg(test)]").next().unwrap_or(chat);
    assert_eq!(
        code.matches("providers.get(&provider_id)").count(),
        1,
        "the chat command must look up only the requested provider"
    );
    for forbidden in [
        "entries()",
        "registry()",
        "instances()",
        ".providers.list",
        "fallback",
    ] {
        assert!(
            !code.contains(forbidden),
            "features/chat must not look at other providers ({forbidden})"
        );
    }
}

/// R-09: every action in the CI workflows is pinned to a full commit SHA, so
/// moving a tag upstream cannot change what runs. The comment after the SHA
/// names the version (`# v4.4.0`).
#[test]
fn workflow_actions_are_pinned_to_commit_shas() {
    let dir = workspace_root().join(".github/workflows");
    let mut checked = 0;
    for entry in std::fs::read_dir(&dir).expect("workflows folder") {
        let path = entry.unwrap().path();
        if !matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("yml" | "yaml")
        ) {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for (n, line) in text.lines().enumerate() {
            let Some(rest) = line
                .trim_start()
                .trim_start_matches("- ")
                .strip_prefix("uses:")
            else {
                continue;
            };
            let reference = rest.split('#').next().unwrap_or_default().trim();
            if reference.starts_with("./") {
                continue; // local action in this repository
            }
            let sha = reference
                .rsplit_once('@')
                .map(|(_, r)| r)
                .unwrap_or_default();
            assert!(
                sha.len() == 40 && sha.chars().all(|c| c.is_ascii_hexdigit()),
                "{}:{}: `{reference}` must be pinned to a full commit SHA",
                path.display(),
                n + 1
            );
            assert!(
                line.contains('#'),
                "{}:{}: add the version as a comment after the SHA",
                path.display(),
                n + 1
            );
            checked += 1;
        }
    }
    assert!(
        checked > 0,
        "no workflow actions found in {}",
        dir.display()
    );
}
