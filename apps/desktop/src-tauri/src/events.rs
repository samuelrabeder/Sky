//! The app event bus: one Tauri event, [`EVENT`] (`sky://event`), carries
//! every backend-to-frontend notification that is not tied to a single IPC
//! call, wrapped in an [`Envelope`] `{ topic, payload, ts }`.
//!
//! - `topic` is `<namespace>.<name>`, for example `resources.lowMemory`. The
//!   namespaces are fixed by [`Namespace`]; each area defines the topics of
//!   its namespace as `Topic` constants next to the code that emits them.
//!   A name is one or more dot-separated camelCase segments
//!   (`[a-z][a-zA-Z0-9]*`); [`Topic::new`] checks this at compile time when
//!   used in a `const`.
//! - `payload` is any serialisable value (camelCase fields, like the rest of
//!   the IPC surface). It is visible to the webview: never put secrets,
//!   API keys or full file paths into it.
//! - `ts` is the emit time in Unix milliseconds.
//!
//! Streams that belong to one request (chat tokens, pull progress) keep their
//! per-call `Channel`; the bus is for app-wide state changes.
//!
//! The frontend side is `apps/desktop/src/lib/events.ts` (`onSkyEvent`). The
//! main window's capability grants `core:event:allow-listen` and
//! `core:event:allow-unlisten` through the `app` feature, and nothing that
//! lets the webview emit.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Serialize, Serializer};
use tauri::{Emitter, Runtime};

/// The Tauri event name every envelope is sent under.
pub const EVENT: &str = "sky://event";

/// The fixed topic namespaces, one per area that pushes events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the namespace list is fixed now; areas start emitting as they land"
    )
)]
pub enum Namespace {
    /// Chat state outside a running stream (for example a conversation
    /// changed elsewhere).
    Chat,
    /// Model downloads.
    Pull,
    /// Permission prompts and decisions (`sky-permissions`).
    Permission,
    /// Push-to-talk, transcription and speech output.
    Voice,
    /// Screen capture.
    Capture,
    /// Agent runs and their steps.
    Agent,
    /// The global emergency stop.
    Stop,
    /// Memory budgets, model unloading and low-memory warnings.
    Resources,
}

impl Namespace {
    /// Every namespace, in declaration order (`EVENT_NAMESPACES` in
    /// `events.ts` mirrors it; a test checks both).
    #[cfg(test)]
    pub const ALL: [Namespace; 8] = [
        Self::Chat,
        Self::Pull,
        Self::Permission,
        Self::Voice,
        Self::Capture,
        Self::Agent,
        Self::Stop,
        Self::Resources,
    ];

    /// The prefix used on the wire.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Pull => "pull",
            Self::Permission => "permission",
            Self::Voice => "voice",
            Self::Capture => "capture",
            Self::Agent => "agent",
            Self::Stop => "stop",
            Self::Resources => "resources",
        }
    }
}

/// A topic: a namespace and a name inside it. Serialises as
/// `"<namespace>.<name>"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Topic {
    namespace: Namespace,
    name: &'static str,
}

impl Topic {
    /// Builds a topic. Panics if `name` is not one or more dot-separated
    /// camelCase segments; in a `const` that is a compile error.
    pub const fn new(namespace: Namespace, name: &'static str) -> Self {
        assert!(
            is_valid_name(name),
            "topic names are dot-separated segments of the form [a-z][a-zA-Z0-9]*"
        );
        Self { namespace, name }
    }
}

/// Whether `name` is one or more `.`-separated segments, each matching
/// `[a-z][a-zA-Z0-9]*`.
pub const fn is_valid_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let mut i = 0;
    let mut segment_start = true;
    while i < bytes.len() {
        let b = bytes[i];
        if segment_start {
            if !b.is_ascii_lowercase() {
                return false;
            }
            segment_start = false;
        } else if b == b'.' {
            segment_start = true;
        } else if !b.is_ascii_alphanumeric() {
            return false;
        }
        i += 1;
    }
    !segment_start
}

impl fmt::Display for Topic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.namespace.as_str(), self.name)
    }
}

impl Serialize for Topic {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// What the frontend receives for every [`EVENT`].
#[derive(Debug, Clone, Serialize)]
pub struct Envelope<P> {
    pub topic: Topic,
    pub payload: P,
    /// Emit time, Unix milliseconds.
    pub ts: u64,
}

impl<P> Envelope<P> {
    /// An envelope stamped with the current time.
    pub fn now(topic: Topic, payload: P) -> Self {
        Self {
            topic,
            payload,
            ts: unix_millis(SystemTime::now()),
        }
    }
}

/// Milliseconds since the Unix epoch; 0 for a clock set before 1970.
pub fn unix_millis(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Sends events on the bus. Implemented for everything that can emit Tauri
/// events (`AppHandle`, `App`, windows and webviews); the event always goes
/// to every listener, the main window's capability decides who may listen.
pub trait EmitSkyEvent<R: Runtime> {
    /// Emits `payload` under `topic`, stamped with the current time.
    fn emit_sky_event<P: Serialize + Clone>(&self, topic: Topic, payload: P) -> tauri::Result<()>;
}

impl<R: Runtime, T: Emitter<R>> EmitSkyEvent<R> for T {
    fn emit_sky_event<P: Serialize + Clone>(&self, topic: Topic, payload: P) -> tauri::Result<()> {
        self.emit(EVENT, Envelope::now(topic, payload))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use tauri::Listener;

    use super::*;

    const LOW_MEMORY: Topic = Topic::new(Namespace::Resources, "lowMemory");

    #[test]
    fn topics_serialise_as_namespace_dot_name() {
        assert_eq!(LOW_MEMORY.to_string(), "resources.lowMemory");
        assert_eq!(
            serde_json::to_value(Topic::new(Namespace::Chat, "title.changed")).unwrap(),
            serde_json::json!("chat.title.changed")
        );
    }

    #[test]
    fn namespaces_are_unique_lowercase_words() {
        let mut names: Vec<_> = Namespace::ALL.iter().map(|n| n.as_str()).collect();
        assert_eq!(
            names,
            [
                "chat",
                "pull",
                "permission",
                "voice",
                "capture",
                "agent",
                "stop",
                "resources"
            ]
        );
        for n in &names {
            assert!(is_valid_name(n) && !n.contains('.'), "{n}");
        }
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Namespace::ALL.len());
    }

    /// `events.ts` lists the same namespaces in the same order, and listens
    /// on the same event name.
    #[test]
    fn typescript_mirror_matches() {
        let ts = include_str!("../../src/lib/events.ts");
        let list = ts
            .split("EVENT_NAMESPACES = [")
            .nth(1)
            .and_then(|r| r.split(']').next())
            .expect("EVENT_NAMESPACES in events.ts");
        let names: Vec<_> = list
            .split(',')
            .map(|n| n.trim().trim_matches('"'))
            .filter(|n| !n.is_empty())
            .collect();
        let expected: Vec<_> = Namespace::ALL.iter().map(|n| n.as_str()).collect();
        assert_eq!(names, expected);
        assert!(ts.contains(&format!("SKY_EVENT = \"{EVENT}\"")));
    }

    #[test]
    fn topic_names_are_checked() {
        for ok in ["done", "lowMemory", "a.b", "step2.started", "x"] {
            assert!(is_valid_name(ok), "{ok}");
        }
        for bad in [
            "",
            ".",
            "a.",
            ".a",
            "a..b",
            "Done",
            "2fast",
            "low-memory",
            "low_memory",
            "a b",
            "a.*",
            "ünï",
        ] {
            assert!(!is_valid_name(bad), "{bad:?}");
        }
    }

    #[test]
    #[should_panic(expected = "topic names")]
    fn invalid_topic_panics_at_runtime() {
        let name = String::from("Bad");
        let _ = Topic::new(Namespace::Chat, name.leak());
    }

    #[test]
    fn envelope_wire_format() {
        #[derive(Clone, Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Payload {
            free_mb: u64,
        }
        let envelope = Envelope {
            topic: LOW_MEMORY,
            payload: Payload { free_mb: 512 },
            ts: 1_766_102_400_000,
        };
        assert_eq!(
            serde_json::to_value(&envelope).unwrap(),
            serde_json::json!({
                "topic": "resources.lowMemory",
                "payload": { "freeMb": 512 },
                "ts": 1_766_102_400_000_u64,
            })
        );
        let empty = Envelope {
            topic: Topic::new(Namespace::Stop, "requested"),
            payload: (),
            ts: 0,
        };
        assert_eq!(
            serde_json::to_string(&empty).unwrap(),
            r#"{"topic":"stop.requested","payload":null,"ts":0}"#
        );
    }

    #[test]
    fn timestamps_are_unix_millis() {
        assert_eq!(unix_millis(UNIX_EPOCH), 0);
        assert_eq!(
            unix_millis(UNIX_EPOCH + Duration::from_millis(1_234)),
            1_234
        );
        assert_eq!(unix_millis(UNIX_EPOCH - Duration::from_secs(1)), 0);
        let before = unix_millis(SystemTime::now());
        let ts = Envelope::now(LOW_MEMORY, ()).ts;
        assert!(ts >= before && ts <= unix_millis(SystemTime::now()));
    }

    #[test]
    fn emit_reaches_listeners_of_the_bus_event() {
        let app = tauri::test::mock_app();
        let received = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&received);
        app.listen_any(EVENT, move |event| {
            sink.lock().unwrap().push(event.payload().to_owned());
        });
        app.handle()
            .emit_sky_event(LOW_MEMORY, serde_json::json!({ "freeMb": 1 }))
            .unwrap();

        let received = received.lock().unwrap();
        assert_eq!(received.len(), 1);
        let value: serde_json::Value = serde_json::from_str(&received[0]).unwrap();
        assert_eq!(value["topic"], "resources.lowMemory");
        assert_eq!(value["payload"], serde_json::json!({ "freeMb": 1 }));
        assert!(value["ts"].as_u64().unwrap() > 0);
    }
}
