# ADR 0005: Settings store and model management

- Status: Accepted (chapter 06)
- Date: 2026-12-19

## Context

Chapter 06 needs persistent application settings (theme, hotkey, autostart, window behaviour, default chat model, first-run state) and a model manager for Ollama (details, pull with progress and cancel, delete). The roadmap asks for SQLite with versioned migrations and a reserved schema for later permission and consent data. Provider configuration already works and is stored in `providers.json` with keys in the OS credential store ([ADR 0004](0004-provider-capabilities-and-config.md)).

## Decision

### Storage

- New workspace crate `crates/sky-store` (no Tauri types) using `rusqlite` with the `bundled` feature, so no system SQLite is needed.
- Database file `sky.db` in the app data directory (`app.path().app_data_dir()`).
- Migrations are an ordered list of SQL scripts embedded in the binary. `PRAGMA user_version` holds the applied version; each migration runs in one transaction. A database whose `user_version` is newer than the binary knows is opened read-only for settings and never written (same rule as `providers.json`).
- A database that cannot be opened or fails its integrity check is renamed to `sky.db.invalid-<unix-ts>` and a fresh database is created; the app shows a warning through `app_info.warnings`. Nothing is deleted.
- Settings are stored as one row per key (`settings(key TEXT PRIMARY KEY, value TEXT NOT NULL /* JSON */, updated_at INTEGER NOT NULL)`). Unknown keys are kept; invalid values fall back to the default for that key only and are reported as a warning.
- Reserved tables created by migration 1 and not yet used: `permission_policy` and `provider_consent`. Their columns are documented in the migration and may change before chapter 11 uses them.
- `providers.json` stays as it is. Moving it into SQLite would rewrite working, reviewed code for no user benefit.
- Secrets are never written to SQLite.

### Settings

```ts
type Theme = "system" | "light" | "dark";
interface ModelRef { providerId: string; modelId: string }
interface AppSettings {
  theme: Theme;                 // default "system"
  hotkey: string;               // Tauri accelerator, default "CommandOrControl+Shift+Space"
  autostart: boolean;           // default false
  alwaysOnTop: boolean;         // default true
  defaultChatModel: ModelRef | null; // default null
  firstRunCompleted: boolean;   // default false
}
type SettingsPatch = Partial<AppSettings>;
```

Only roles that have an effect today are exposed. The vision and planner roles arrive with the features that use them (chapters 10 and 13); there are no settings without an effect.

Side effects are applied by the shell when a patch is saved:

| Setting | Effect | On failure |
|---|---|---|
| `hotkey` | Unregister the old global shortcut, register the new one | Re-register the old one, keep the old value, return `invalidSetting` |
| `autostart` | `tauri-plugin-autostart` enable/disable | Keep the old value, return `settingFailed` |
| `alwaysOnTop` | `window.set_always_on_top` | Keep the old value, return `settingFailed` |
| `theme` | Applied by the UI (`dark` class on `<html>`) | – |
| `defaultChatModel` | Used by the UI at startup before the remembered selection | Ignored if the provider or model no longer exists |

Startup selection: if `defaultChatModel` names an existing provider it is used, even a hosted one, because the user picked it explicitly in Settings. Otherwise the existing local-only rule applies.

### Model management (Ollama only)

- `sky-providers` gets an optional `ModelManager` trait, exposed through `Provider::model_manager(&self) -> Option<&dyn ModelManager>` (default `None`). Only `OllamaProvider` implements it, using `POST /api/show`, `POST /api/pull` (NDJSON progress stream) and `DELETE /api/delete`.
- Pull progress is streamed like chat: a `Stream` of `PullEvent`s, cancelled by dropping it. Same stream timeouts as chat for the first record and between records.
- Model names are validated before any request: 1–200 characters from `[A-Za-z0-9._:/@+-]`, no leading `/` or `-`, no `..`.
- `ProviderEntry` gains `canManageModels: boolean`.

### IPC additions

| Command | Arguments | Returns |
|---|---|---|
| `get_settings` | – | `AppSettings` |
| `update_settings` | `patch: SettingsPatch` | `AppSettings` (the stored result) |
| `reset_settings` | – | `AppSettings` |
| `model_details` | `providerId`, `modelId` | `ModelDetails` |
| `pull_model` | `requestId`, `providerId`, `model`, `onEvent: Channel<PullEvent>` | `"completed" \| "cancelled"` |
| `cancel_pull` | `requestId` | `boolean` |
| `delete_model` | `providerId`, `modelId` | `null` |

```ts
interface ModelDetails {
  id: string;
  family: string | null;
  families: string[];
  parameterSize: string | null;
  quantization: string | null;
  format: string | null;
  sizeBytes: number | null;
  modifiedAt: string | null;     // RFC 3339 as reported by the server
  capabilities: ModelCapabilities;
  license: string | null;        // first 2000 characters
}
type PullEvent =
  | { type: "progress"; status: string; digest: string | null; total: number | null; completed: number | null }
  | { type: "done" };
```

New error codes: `invalidSetting`, `settingFailed`, `unsupported` (model management on a provider without a manager). Pull failures use the existing provider codes.

`delete_model` is destructive; the UI asks for confirmation first. Only one pull per provider and model runs at a time (`invalidRequest` otherwise); at most 2 pulls overall.

### First run

When `firstRunCompleted` is false the empty state shows a short welcome: whether Ollama was found, and actions to detect local servers, open the model manager or open Settings. "Done" sets `firstRunCompleted`. There is no account and nothing is sent anywhere.

## Amendments after review (chapter 06)

- Only `NotADatabase`/`DatabaseCorrupt` errors or a failed integrity check move the database aside. Locked, unreadable or full-disk errors fall back to in-memory settings and leave the file untouched.
- The version is read through a read-only connection first; a newer database is never opened for writing or integrity-checked.
- Journal files (`-journal`, `-wal`, `-shm`) are moved before the main file, with rollback on failure.
- Hotkeys need a modifier other than Shift, except F1–F24. A stored hotkey that fails this check or cannot be registered falls back to the default at runtime with a warning; the stored value is kept. Saving the same hotkey again retries registration. `app_info.shortcut` is empty while no shortcut is registered.
- `reset_settings` keeps `firstRunCompleted`. If the default hotkey cannot be registered, the other keys are still reset and a warning is shown.
- Autostart launches Sky with `--autostarted`; with a tray available the window then starts hidden.
- Pulls use their own idle timeout of 300 s (chat stays at 60 s). Progress events are coalesced to about 10 per second; the first event, status changes and the last progress are always sent.
- `delete_model` is refused while the same model is being pulled.
- `ProviderEntry` gains `endpointLocked`: true for the built-in Ollama while `SKY_OLLAMA_URL` overrides its address. The UI then shows the URL read-only.
- A saved hosted `defaultChatModel` is used at startup only if that provider is available and still lists the model; otherwise the local-only rule applies and the UI says so.
- If the selected provider turns from local to remote (or moves to another remote host) through an edit, the current conversation is cleared so earlier local history is never sent to the new host.
- `rusqlite` 0.44 (bundled SQLite via `libsqlite3-sys` 0.41) because older bundled SQLite versions are affected by RUSTSEC-2026-0459.

## Consequences

- One more native dependency (bundled SQLite, compiled with the C toolchain already required by Tauri).
- Settings survive restarts; a broken database never blocks startup.
- `SKY_OLLAMA_URL` remains an override; the built-in Ollama endpoint can now be edited in Settings through `update_provider`.
