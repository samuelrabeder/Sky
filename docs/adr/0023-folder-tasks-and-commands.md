# ADR 0023: Tasks in a folder, permission levels and running commands

- Status: Proposed. Needs a security review before the first command runs. Built so far: the folder, the write tools, the task grant with the levels **Plan**, **Ask** and **Accept edits**, and the view in the window (2026-12-28). **Automatic** does not exist in the code.
- Date: 2026-12-27

## Context

Chats can read files after a question (tools in the chat). The next step is a task: the model works in one folder over many steps, changes files, runs programs and uses Git. Two rules of today stand in the way:

- `shell.execute` is Critical and is asked every time. A test run after each edit would mean dozens of questions, and people stop reading them.
- Every file that is read taints the run, so a remembered `file.write` no longer applies.

Both rules are right for a chat that can touch the whole home folder. A task is narrower: one folder, one goal, an undo.

## Decision

### Task

A task is a chat with a folder. The user picks the folder in the system dialog; the model never does. The home folder itself, a drive root and every place `PathPolicy` protects cannot be a task folder. The folder is resolved once at the start, and every path is resolved and checked again right before use.

### Levels

The user picks the level per task and can change it at any time. It lives in memory and returns to **Ask** when Sky restarts.

| Level | Read in the folder | Write in the folder | Commands |
|---|---|---|---|
| **Plan** | yes | no | no |
| **Ask** (default) | yes | question with the diff | question with the full command |
| **Accept edits** | yes | yes, with undo | question |
| **Automatic** | yes | yes, with undo | commands the user listed for this task, inside the sandbox; others ask |

There is no level that skips all questions. Anything outside the folder is a normal request to the broker, at every level.

### Task grant

The broker gets one new kind of entry instead of an exception in the tools. A `TaskGrant` holds the task id, the resolved folder, the level and the listed commands.

- Only a click in the window creates or raises one. A model, a tool result or a phone ([ADR 0024](0024-phone-access.md)) cannot.
- It is never written to disk. It ends with the task, a restart and the emergency stop, and any revoke in the settings ends it too.
- It may answer a tainted request, which stored entries may not. That is its purpose, and the reason for its narrow scope.
- `denyAlways` and `askAlways` still win over it.

How it is built (`sky_permissions::task`):

- **Plan** refuses every capability that changes something, outside the folder as well. Reading outside the folder asks as usual. A connected tool may change things without Sky knowing, so in **Plan** it asks each time, also with a stored "always".
- The grant names the recipient the user agreed to. If the provider changes, reading asks until the user agrees to the new one; choosing a level is not such a consent.
- A change of the level or the recipient ends approvals that were given but not used yet. A question that was open when the user chose **Plan** cannot be answered with yes any more.
- The user can add a message while the model works. It is read between two steps and stored with the reply. It is not an approval and does not change the level.

### Files that always ask

These can start programs later, so writing them inside the folder asks at every level:

- `.git/` (never written directly; only the Git tool changes it)
- every file or folder whose name starts with a dot, except `.gitignore` and `.editorconfig`: build servers, hooks, shells, editors and other assistants keep their settings there, and a list of names would miss the next one
- known names without a dot, such as `Jenkinsfile` and `mise.toml`
- files that are executable

The list extends the one from R-40 and lives in `sky-permissions`, not in the tools.

### Writing and undo

Before the first change of a file, Sky keeps the old content in its data folder, per task. The diff comes from the bytes on disk, not from what the model says. If the file changed between question and write, the write is refused. One file is one question (`Request::change` in `sky-permissions`, a `FileChange` made by `FileChange::between`), so accepting and rejecting per file is the broker's normal answer. A stored permission does not answer it. Undo restores one file or the whole task, and refuses files that were changed by someone else since. Undo does not cover what a command changed; the window says so.

How it is built (`sky_agent::workspace`, `sky_agent::builtin::write`, feature `folders`):

- The folder is opened by the backend from its own system dialog. The window gets an id and can never name a path. The home folder and everything above it, drive roots, folders around Sky's own data and protected places are refused. The id stops working with a close, an emergency stop and a restart.
- `write_file` creates a file, with missing folders, or replaces all of its text. `edit_file` replaces one passage that must occur exactly once, unless the model asks for all. UTF-8 text up to 1 MiB only. A file that uses `\r\n` throughout keeps it.
- A plan that asks for `file.write` without exactly one change to show is not run.
- Right before writing the path is resolved again and the file must hold the very bytes that were compared. A new file never replaces one that appeared meanwhile. The text goes to a temporary file in the same folder that then takes the place of the old one; its permissions are kept. A write-protected file is not replaced. A hard link to the file elsewhere keeps the old text.
- The tools read the file before the question. A failure that would tell the model something about the text ("does not occur", "occurs 3 times", "not a text file") is therefore only given after a question to read the file.
- The list of files that always ask is not needed at level **Ask**, where every write asks. `.git`, editor folders, shell start files, credentials and Sky's own data are refused altogether. Scripts that a build runs (`package.json`, `build.rs`, a `Makefile`) are ordinary files: with **Accept edits** they change without a question, and run when the user builds.
- Undo survives a restart. The old content is in `undo/<task>/` in Sky's data folder, readable by the user only, unencrypted, and is deleted 30 days after the last change or on request. If the user edits a file Sky changed and Sky changes it again, undo returns to the user's version.
- If the old content cannot be kept, nothing is written.

### Commands

- A command is a program and a list of arguments. There is no shell in between. A command that needs one (pipes, `&&`) runs as `sh -c` or `powershell -Command`, always asks and is never listed.
- A listed command is matched on the program and its leading arguments, for example `cargo test`. Interpreters and wrappers (`python`, `node`, `env`, `sudo`, `xargs`) cannot be listed.
- Environment: a short allow list. API keys, tokens and Sky's own variables are not passed on.
- No input, no terminal. Default limit 2 minutes, at most 10. The model gets the first and last part of the output, 64 KiB in total, framed as untrusted.
- Each command has its own process group (Windows: job object). Stop, emergency stop, the time limit and quitting Sky end the whole group.
- The activity log records program, arguments (redacted), folder, exit code and duration, not the output.

### Sandbox

**Automatic** exists only where the sandbox works. Without it a listed `cargo test` could run a build script the model has just written, and that could read the keychain.

| System | Means | State |
|---|---|---|
| Linux 6.2 or newer | Landlock for files, seccomp for sockets | prototype in `crates/sky-sandbox`, not used by the app |
| Older Linux | none | **Automatic** is not offered |
| macOS, Windows | none chosen | **Automatic** is not offered |

Inside the sandbox a command can write only the task folder and a private temp folder, cannot read the home folder except listed tool caches, and has no network. A command that needs the network asks and names it.

What the prototype showed (2026-12-27, Linux 6.18, x86-64, in a container; as root, and without the `cargo` run also as a normal user):

- A real `cargo test` runs in it. A build script that reads a file outside the folder fails.
- `/proc` must stay closed. With it open, a command could read the environment of Sky's own process, although Landlock was active. Only four harmless entries are readable now.
- The socket rule also stops local ones: no D-Bus, so no keychain, and no SSH agent. Tests that start a server on `127.0.0.1` fail for the same reason and have to ask.
- A listed folder is readable as a whole. `~/.cargo` holds credentials, so only its subfolders may be listed.
- **Landlock cannot protect a part of the task folder.** A command could write `.git/hooks`, and the user's next `git` would run it. Therefore **Automatic** works only in a separate Git worktree: the repository data, hooks and settings are then outside the folder. In the worktree `.git` is a small file; Sky compares it after every command and its Git tool never trusts the folder's own copy.
- What a command writes is still foreign code. The sandbox ends where the user runs the result; the window says so before the changes are taken over.

Open: a common desktop distribution, ARM64 at runtime, limits for processes and memory.

### Online models

File content and command output go to the model. With an online provider the task start names the recipient once, and redaction runs as in the chat. Redaction is partial; the text must not promise more.

## Order of work

1. `TaskGrant` in `sky-permissions` with tests for expiry, taint, deny precedence and folder escape through links.
2. Write tools with diff and undo at level **Ask**, then **Accept edits**.
3. Commands at level **Ask**.
4. Git tool: status, diff, own worktree, commit. Hooks do not run, because `.git/hooks` counts as foreign code. Push asks every time.
5. **Automatic** on Linux with `sky-sandbox`, in a separate worktree, after a security review.

## Tests that must exist

- A file in the folder says "run this command" and a scripted model obeys: the question appears, and **Automatic** does not run it.
- A link inside the folder points outside: read and write are refused.
- A listed `cargo test` with a build script that reads a file outside the folder fails.
- A stop during a command that has started children leaves no process behind.
- The file changes between question and write: refused.

## Alternatives

- **Remember `shell.execute` for a folder:** simple, but it would survive the task and apply to tainted requests.
- **A level without any questions:** one hostile file would be enough to lose the home folder.
- **Containers:** strong, but they need Docker or Podman and do not see the user's tools.
