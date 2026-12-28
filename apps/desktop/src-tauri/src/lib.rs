mod cli;
mod error;
mod events;
mod features;
mod files;
mod logging;
mod mcp;
mod memory;
mod permissions;
mod providers;
mod pull_progress;
mod redact;
mod rendering;
mod resources;
mod secrets;
mod settings;
mod shell;
mod speech_model;
mod state;
mod updates;
mod voice;

#[cfg(test)]
mod security_checks;

use tauri::Manager;

pub fn run() {
    // Before anything else, so no panic prints an unredacted message. The
    // log file itself is opened in `setup`, once the log directory is known.
    logging::install_panic_hook();

    // Maintenance commands (--restore-data, --purge-user-data, ...) run
    // without a window; see `cli`.
    if let Some(code) = cli::run_if_requested() {
        std::process::exit(code);
    }
    updates::early_portable_setup();
    rendering::early_setup();
    let mut context = tauri::generate_context!();
    updates::inject_plugin_config(&mut context);
    updates::apply_portable_directories(&mut context);

    let builder = tauri::Builder::default()
        // Must be registered first so a second launch exits before anything
        // else initialises; the running instance just comes to the front.
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            shell::show_main_window(app);
        }))
        // Drag and drop is off, so a dropped link would navigate the webview;
        // only the app's own pages may load.
        .plugin(shell::navigation_guard())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        // Driven from Rust only (see `settings`); the capability file grants
        // the webview no autostart permissions.
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .app_name("Sky")
                .args([shell::AUTOSTART_ARG])
                .build(),
        )
        // Driven from Rust only (see `files`); the capability file grants the
        // webview no dialog permissions.
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let log_dir = app.path().app_log_dir().ok();
            let log_problem = logging::init(log_dir.as_deref()).err();
            tracing::info!(version = env!("CARGO_PKG_VERSION"), "Sky starting");

            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            #[cfg(windows)]
            shell::hide_from_taskbar(app.handle());

            let (config_dir, data_dir) = updates::resolve_dirs(app.handle());
            // Before the database is opened: a rollback may restore data.
            app.manage(updates::Updates::start(
                config_dir.as_deref(),
                data_dir.as_deref(),
            ));
            app.manage(state::AppState::from_env(
                config_dir.as_deref(),
                data_dir.as_deref(),
            ));
            let state = app.state::<state::AppState>();
            if data_dir.is_none() {
                state.add_warning(
                    "No data directory is available; settings cannot be saved this session.".into(),
                );
            }
            if let Some(problem) = log_problem {
                state.add_warning(format!("Diagnostics are not saved to a file: {problem}."));
            }

            // Tray, stored settings and the other per-feature startup work.
            features::setup(app.handle())?;
            updates::spawn_background(app.handle());
            // Started by the login item: stay in the tray instead of
            // opening a window, but only if there is a tray to come back to.
            if shell::started_by_autostart(std::env::args()) && state.tray_available() {
                shell::hide_main_window(app.handle());
            }
            Ok(())
        })
        .on_window_event(shell::on_window_event)
        .invoke_handler(features::invoke_handler());
    // Only builds made for releases carry a signing key; others have no
    // updater plugin at all.
    let builder = if updates::feed_config().is_some() {
        builder.plugin(tauri_plugin_updater::Builder::new().build())
    } else {
        builder
    };
    builder
        .build(context)
        .expect("failed to start Sky")
        .run(|app, event| {
            // Quitting ends the process at once, before the stop action that
            // runs on its own thread is through.
            if let tauri::RunEvent::Exit = event {
                if let Some(mcp) = app.try_state::<mcp::McpState>() {
                    mcp.stop_all();
                }
            }
        });
}
