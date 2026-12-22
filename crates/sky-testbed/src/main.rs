//! Sky Testbed: a small, deterministic window for automation tests.
//!
//! It exposes its controls through the platform accessibility API (via
//! AccessKit) and writes every interaction as one JSON object per line to
//! the file given with `--log`, so that tests can check exactly what
//! arrived. It has no network access and touches no other files.
//!
//! Usage: `sky-testbed [--log PATH] [--title TITLE] [--pos X,Y] [--size W,H]`

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use eframe::egui;
use serde_json::json;

struct Options {
    log: Option<PathBuf>,
    title: String,
    pos: Option<[f32; 2]>,
    size: [f32; 2],
}

fn pair(s: &str) -> Option<[f32; 2]> {
    let (a, b) = s.split_once(',')?;
    Some([a.trim().parse().ok()?, b.trim().parse().ok()?])
}

fn parse_args() -> Result<Options, String> {
    let mut o = Options {
        log: None,
        title: "Sky Testbed".into(),
        pos: None,
        size: [480.0, 560.0],
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut val = || args.next().ok_or_else(|| format!("{a} needs a value"));
        match a.as_str() {
            "--log" => o.log = Some(PathBuf::from(val()?)),
            "--title" => o.title = val()?,
            "--pos" => o.pos = Some(pair(&val()?).ok_or("--pos expects X,Y")?),
            "--size" => o.size = pair(&val()?).ok_or("--size expects W,H")?,
            "--help" | "-h" => {
                return Err(
                    "usage: sky-testbed [--log PATH] [--title TITLE] [--pos X,Y] [--size W,H]"
                        .into(),
                )
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(o)
}

/// Payload of the drag-and-drop source.
struct Card;

struct Testbed {
    log: Option<File>,
    name: String,
    secret: String,
    count: u32,
    enabled: bool,
    dropped: u32,
    last_key: String,
    scroll_offset: f32,
    logged_scroll: i64,
    canvas_click: Option<[i32; 2]>,
}

impl Testbed {
    fn record(&mut self, v: serde_json::Value) {
        if let Some(f) = &mut self.log {
            let _ = writeln!(f, "{v}");
            let _ = f.flush();
        }
    }
}

impl eframe::App for Testbed {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let events = ui.input(|i| i.events.clone());
        let any_text_focus = ui.ctx().memory(|m| m.focused().is_some());
        for e in &events {
            match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    let mut name = String::new();
                    if modifiers.ctrl {
                        name.push_str("Ctrl+");
                    }
                    if modifiers.shift {
                        name.push_str("Shift+");
                    }
                    if modifiers.alt {
                        name.push_str("Alt+");
                    }
                    name.push_str(key.name());
                    self.last_key = name.clone();
                    self.record(json!({"event": "key", "key": name, "textFocus": any_text_focus}));
                }
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    ..
                } => {
                    self.record(json!({"event": "button", "button": format!("{button:?}"),
                        "pressed": pressed, "x": pos.x.round(), "y": pos.y.round()}));
                }
                _ => {}
            }
        }

        ui.heading("Sky Testbed");
        ui.horizontal(|ui| {
            let l = ui.label("Name");
            let r = ui
                .add(egui::TextEdit::singleline(&mut self.name).desired_width(240.0))
                .labelled_by(l.id);
            if r.changed() {
                let v = self.name.clone();
                self.record(json!({"event": "text", "field": "Name", "value": v}));
            }
        });
        ui.horizontal(|ui| {
            let l = ui.label("Secret");
            let r = ui
                .add(
                    egui::TextEdit::singleline(&mut self.secret)
                        .password(true)
                        .desired_width(240.0),
                )
                .labelled_by(l.id);
            if r.changed() {
                // Only the length is logged; the testbed treats it as secret too.
                let n = self.secret.chars().count();
                self.record(json!({"event": "secret", "length": n}));
            }
        });
        ui.horizontal(|ui| {
            if ui.button("Increment").clicked() {
                self.count += 1;
                let c = self.count;
                self.record(json!({"event": "click", "control": "Increment", "count": c}));
            }
            ui.label(format!("Count: {}", self.count));
        });
        if ui.checkbox(&mut self.enabled, "Enabled").changed() {
            let v = self.enabled;
            self.record(json!({"event": "toggle", "control": "Enabled", "checked": v}));
        }
        ui.label(format!("Last key: {}", self.last_key));

        ui.separator();
        ui.horizontal(|ui| {
            let src = ui.dnd_drag_source(egui::Id::unique("card"), Card, |ui| {
                ui.add_sized(
                    [120.0, 40.0],
                    egui::Label::new("Drag me").sense(egui::Sense::empty()),
                );
            });
            let _ = src;
            ui.add_space(40.0);
            let (_, dropped) = ui.dnd_drop_zone::<Card, ()>(egui::Frame::group(ui.style()), |ui| {
                ui.set_min_size(egui::vec2(140.0, 40.0));
                ui.label(format!("Drop here ({})", self.dropped));
            });
            if dropped.is_some() {
                self.dropped += 1;
                let d = self.dropped;
                self.record(json!({"event": "drop", "count": d}));
            }
        });

        ui.separator();
        let out = egui::ScrollArea::vertical()
            .id_salt("rows")
            .max_height(140.0)
            .show(ui, |ui| {
                for i in 0..100 {
                    ui.label(format!("Row {i}"));
                }
            });
        self.scroll_offset = out.state.clamped_offset().y;
        let rounded = self.scroll_offset.round() as i64;
        if rounded != self.logged_scroll {
            self.logged_scroll = rounded;
            self.record(json!({"event": "scroll", "offset": rounded}));
        }
        ui.label(format!("Scroll offset: {rounded}"));

        ui.separator();
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(200.0, 60.0), egui::Sense::click());
        ui.painter()
            .rect_filled(rect, 4.0, egui::Color32::from_rgb(40, 90, 160));
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            match self.canvas_click {
                Some([x, y]) => format!("Canvas {x},{y}"),
                None => "Canvas".into(),
            },
            egui::FontId::proportional(16.0),
            egui::Color32::WHITE,
        );
        if resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                let rel = [
                    (p.x - rect.min.x).round() as i32,
                    (p.y - rect.min.y).round() as i32,
                ];
                self.canvas_click = Some(rel);
                self.record(json!({"event": "canvas", "x": rel[0], "y": rel[1]}));
            }
        }
    }
}

fn main() {
    let opts = match parse_args() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let log = match &opts.log {
        Some(p) => match OpenOptions::new().create(true).append(true).open(p) {
            Ok(f) => Some(f),
            Err(e) => {
                eprintln!("cannot open log {}: {e}", p.display());
                std::process::exit(2);
            }
        },
        None => None,
    };
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(opts.title.clone())
        .with_inner_size(opts.size)
        .with_app_id("sky-testbed");
    if let Some(p) = opts.pos {
        viewport = viewport.with_position(p);
    }
    let native = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let mut app = Testbed {
        log,
        name: String::new(),
        secret: String::new(),
        count: 0,
        enabled: false,
        dropped: 0,
        last_key: "none".into(),
        scroll_offset: 0.0,
        logged_scroll: 0,
        canvas_click: None,
    };
    app.record(json!({"event": "started", "pid": std::process::id()}));
    let title = opts.title.clone();
    if let Err(e) = eframe::run_native(&title, native, Box::new(|_cc| Ok(Box::new(app)))) {
        eprintln!("sky-testbed: {e}");
        std::process::exit(1);
    }
}
