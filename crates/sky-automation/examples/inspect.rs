//! Developer tool: shows what the engine sees on this machine, read-only.
//!
//! ```sh
//! cargo run -p sky-automation --example inspect               # platform, monitors, windows
//! cargo run -p sky-automation --example inspect -- "Testbed"  # plus that window's controls
//! ```
//!
//! It runs in guide mode with a gate that allows only reads, so it cannot
//! change anything.

use std::sync::Arc;

use sky_automation::model::{Element, WindowSelector};
use sky_automation::platform::native_backend;
use sky_automation::policy::StaticGate;
use sky_automation::*;

fn print_tree(e: &Element, depth: usize) {
    let b = e
        .bounds
        .map(|b| format!(" [{}×{} at {},{}]", b.width, b.height, b.x, b.y))
        .unwrap_or_default();
    let v = e
        .value
        .as_deref()
        .map(|v| format!(" = {v:?}"))
        .unwrap_or_default();
    let secure = if e.state.secure { " (protected)" } else { "" };
    println!(
        "{}{:?} {:?}{v}{secure}{b} {:?}",
        "  ".repeat(depth),
        e.role,
        e.name.as_deref().unwrap_or(""),
        e.actions
    );
    for c in &e.children {
        print_tree(c, depth + 1);
    }
}

fn main() {
    let backend = native_backend();
    println!("platform: {} / {}", backend.info.os, backend.info.session);
    for f in &backend.info.features {
        println!("  {:?}: {:?} — {}", f.capability, f.support, f.note);
    }
    for p in backend.os_permissions() {
        println!("  OS permission {:?}: {:?}", p.permission, p.state);
    }
    let kill = KillSwitch::new();
    let engine = Engine::new(
        backend,
        kill,
        EngineConfig {
            mode: Mode::Guide,
            ..EngineConfig::default()
        },
    )
    .with_gate(Arc::new(StaticGate::read_only()));
    // Read-only runs still need an armed stop; this tool reads only.
    engine.kill_switch().arm("inspect-tool");

    let mut steps = vec![
        Step::new(Action::ListMonitors),
        Step::new(Action::ListWindows),
    ];
    if let Some(title) = std::env::args().nth(1) {
        steps.push(Step::new(Action::InspectWindow {
            window: WindowSelector::title(title),
            max_depth: None,
        }));
    }
    let report = engine.run(&steps, RunOptions::default());
    for s in &report.steps {
        match &s.outcome {
            Some(Outcome::Monitors(ms)) => {
                for m in ms {
                    println!(
                        "monitor {} {:?} primary={} work={:?}",
                        m.id, m.bounds, m.primary, m.work_area
                    );
                }
            }
            Some(Outcome::Windows(ws)) => {
                for w in ws {
                    println!(
                        "window {} {:?} app={:?} pid={:?} {:?} focused={}",
                        w.id.0, w.title, w.app_name, w.pid, w.bounds, w.focused
                    );
                }
            }
            Some(Outcome::Tree(t)) => print_tree(t, 0),
            _ => {}
        }
        if let Some(e) = &s.error {
            println!("step {}: {e}", s.index);
        }
    }
}
