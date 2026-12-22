# Extension manifest

Every integration is described by a manifest. Installed extensions ship it as `sky-extension.json`; built-in integrations build the same structure in code. Parsing is strict: unknown fields are rejected, and validation reports all problems at once. Maximum size: 64 KiB.

## Example

```json
{
  "schemaVersion": 1,
  "id": "org.example.notes",
  "name": "Notes",
  "version": "0.3.1",
  "description": "Search my notes",
  "author": "Example",
  "license": "MIT",
  "sdk": "^1.0",
  "entry": {
    "type": "mcpStdio",
    "command": "/opt/notes/server",
    "args": ["--stdio"],
    "env": {"NOTES_LOG": "warn"},
    "credentialEnv": {"NOTES_TOKEN": "token"}
  },
  "permissions": [
    {"kind": "process", "scope": "/opt/notes/server", "reason": "Start the notes server", "required": true},
    {"kind": "credential", "scope": "token", "reason": "Authenticate to the notes service"}
  ],
  "credentials": [
    {"slot": "token", "label": "API token", "description": "Created in the notes app settings", "required": false}
  ],
  "timeoutMs": 20000
}
```

A complete, installable example is in [examples/sky-extension.json](examples/sky-extension.json).

## Fields

| Field | Type | Rules |
|---|---|---|
| `schemaVersion` | integer | Must be `1` |
| `id` | string | 3–64 characters, at least two dot-separated lower-case segments (`[a-z][a-z0-9-]*`). `sky.` is reserved for built-in integrations |
| `name` | string | 1–64 characters, no control characters |
| `version` | string | Semantic version of the extension |
| `description` | string | 1–500 characters |
| `author`, `license`, `homepage` | string, optional | 1–200 characters. `homepage` is shown as text, never opened automatically |
| `sdk` | string | Version requirement on the plugin API, e.g. `^1.0`. `*` is refused. See [COMPATIBILITY.md](COMPATIBILITY.md) |
| `entry` | object | How Sky runs the extension (below) |
| `permissions` | array | At most 32 requests (below) |
| `credentials` | array | At most 8 slots (below) |
| `timeoutMs` | integer, optional | Default per-call limit, 100–300000. The host caps it at its own maximum |

### `entry`

| `type` | Fields | Notes |
|---|---|---|
| `builtin` | – | Only for integrations compiled into Sky; refused in files |
| `mcpStdio` | `command`, `args`, `env`, `credentialEnv`, `cwd` | A local MCP server started as a child process. `command` must equal the scope of a required `process` permission. `args`: at most 64, each ≤1024 characters. `env`: extra non-secret variables. `credentialEnv`: variable name → declared credential slot; the value comes from the OS credential store at start. `cwd`: absolute path; default is an empty folder only the current user can enter, created for each start and removed when the server stops |

The child process starts with a cleared environment plus a short allowlist (`PATH`, `HOME`/`USERPROFILE`, locale and temp variables, Windows system variables) and the variables from `env` and `credentialEnv`.

### `permissions[]`

| Field | Rules |
|---|---|
| `kind` | `fs.read`, `fs.write`, `network`, `process`, `credential` |
| `scope` | Required for `network` (plain host name, lower case, no port), `process` (exact command), `credential` (a declared slot). Forbidden for `fs.read`/`fs.write`: the user chooses folders when granting |
| `reason` | One sentence shown in the permission dialog, 1–200 characters |
| `required` | If true, the extension cannot be enabled until granted |

### `credentials[]`

| Field | Rules |
|---|---|
| `slot` | `[a-z][a-z0-9_]{0,31}`, unique |
| `label`, `description` | Shown in the credential form |
| `required` | If true, the extension cannot be enabled until the value is saved |

Every slot needs a matching `credential` permission request. Saving a value in the UI stores it in the OS credential store and grants that permission.

## Installing and updating

- Sky never scans folders, downloads or installs extensions by itself. Installing is an explicit user action that shows the manifest's name, author, command, arguments and permission requests first.
- A new extension is installed **disabled** with **no grants**.
- Installing a manifest with an existing id is an update. The extension is stopped. If `entry` or `permissions` changed, all its grants are revoked and the user has to grant again.
- Uninstalling removes the extension, its grants and its saved credentials. The activity log keeps its entries.
