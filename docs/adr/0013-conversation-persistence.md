# ADR 0013: Conversation persistence

- Status: Accepted (chapter 07 part 3)
- Date: 2026-12-20

## Context

Until now a chat lived only in the WebView and was lost when the window was reloaded or Sky quit. Chapter 07 part 3 adds a history: several conversations, edits and regenerations that keep the earlier version (branches), search, export, and recovery after a crash. Later chapters (memory, embeddings) build on the stored messages.

## Decision

### Storage

- Conversations live in the existing SQLite database of `sky-store` (`sky.db`), as schema migration 3. Migration 2 is the security thread's permission tables, copied byte for byte so both branches agree on the numbering; it is resolved to that thread's version at integration.
- Tables:
  - `conversations`: title, `title_source` (`none` / `auto` / `user`), provider and model, system prompt, the UI's context summary (opaque JSON, at most 64 KiB), `active_leaf_id`, `pinned`, `created_at` / `updated_at` (unix milliseconds).
  - `messages`: a tree per conversation through `parent_id`. Role `system` / `user` / `assistant`, content, reasoning, metadata of inlined text files (`files`, JSON), status (`complete`, `streaming`, `cancelled`, `error`, `interrupted`), error text, provider and model, usage (opaque JSON). An explicit `seq INTEGER PRIMARY KEY` keeps the row id that the search index refers to stable (`VACUUM` may renumber implicit row ids); `id` is the public identifier.
  - `message_images`: the decoded image bytes as a BLOB (not base64 text, a quarter smaller) plus an optional thumbnail `data:` URL of at most 64 KiB.
- `ON DELETE CASCADE` from conversations to messages and from a message to its images. `messages.parent_id` references `messages(id)` **without** a cascade: SQLite runs cascades as nested triggers, and a reply chain longer than the trigger depth limit (1000) made deleting the conversation fail. Messages leave only together with their conversation, in one statement; `append_message` checks the parent itself. `PRAGMA foreign_keys = ON` is set on every connection the store opens (SQLite leaves it off by default).
- `PRAGMA secure_delete = ON` on every connection: freed pages are overwritten with zeros.
- At most 10,000 messages (all branches) per conversation; the next `append_message` is `invalidRequest`.
- `append_message`, `update_message` and `delete_all_conversations` run in `BEGIN IMMEDIATE` transactions, so their checks cannot go stale under another writer.
- Ids are UUID v4 text generated in Rust. The UI may choose a message id itself (1–64 characters of `A-Z a-z 0-9 _ -`) so it can refer to a turn before the call returns.

### Branches

Editing a user message or regenerating a reply appends a sibling (same parent) instead of overwriting. `active_leaf_id` names the branch on screen; `append_message` moves it to the new message, `set_active_leaf` to a leaf the UI picked. The whole tree is returned by `get_conversation`; the UI derives the active path and sends only that path to the model.

### Search

- FTS5, compiled into the bundled SQLite: `libsqlite3-sys` builds it with `SQLITE_ENABLE_FTS5`, and a unit test checks `sqlite_compileoption_used('ENABLE_FTS5')`, so a dependency change that drops it fails the tests instead of shipping a fallback.
- `messages_fts` is an external-content index over the message text, kept in step by triggers; `conversation_titles_fts` keeps its own copy of the (short) titles.
- A message is indexed only while its status is not `streaming` (the view the index reads from filters the same way). The partial text the UI saves every 2 s is therefore not re-indexed each time; the index is updated when the status leaves `streaming` (complete, cancelled, error, or interrupted by the startup recovery) and whenever the text of a non-streaming message changes. A reply is searchable once it is final.
- NUL and other control characters in a query separate pieces like a space. Tokenizer `unicode61 remove_diacritics 2`, so `cafe` finds `Café` and `muller` finds `Müller`.
- User text is never FTS syntax: it is split at whitespace and each piece becomes a quoted phrase with a prefix star (`"piece"*`), embedded quotes doubled. Operators (`AND`, `NEAR`, `-`, `:`, `^`, parentheses) are searched as text. Pieces without a letter or digit are dropped.
- Snippets mark matches with U+0001 … U+0002. The index reads message text through a view that replaces those two characters by spaces, so every delimiter in a snippet is Sky's own; the UI turns them into `<mark>` elements without interpreting anything as HTML.
- Title hits come first (newest conversation first), then message hits by relevance (`bm25`).

### Listing

`list_conversations(limit?, before?, beforeId?)`: order is pinned first, then `updatedAt` descending, ties broken by `id` descending. The first page (no `before`) holds **every** pinned conversation plus up to `limit` unpinned ones. Later pages hold unpinned conversations after the cursor `(before, beforeId)` = `updatedAt` and `id` of the last conversation of the previous page, compared as a pair, so conversations changed in the same millisecond are neither skipped nor repeated. `beforeId` is optional (added after the first draft of the contract; it needs `before`); without it the cursor is `updatedAt` alone and same-millisecond ties at the boundary are skipped. The UI does not page yet.

### Limits and errors

Validated in Rust (`invalidRequest`): title ≤ 200 characters (one line; raw input over 4 KiB is refused before any clean-up), content ≤ 4 MiB, ≤ 4 images per user message with the same rules as a chat request (`ChatRequest::validate` of `sky-providers`: type, 10 MiB, full base64 decode, leading bytes against the declared type), ≤ 16 file entries, usage ≤ 16 KiB, search text ≤ 500 characters, list ≤ 500 and search ≤ 100 results per call. Unknown ids are `notFound`. A database that this session must not write (a file from a newer Sky) gives `storeReadOnly` for every write while reads keep working; a failing database is `ioError`.

### Crash recovery

When the store opens, every message still `streaming` becomes `interrupted` (its partial text is kept; the UI persists partial text at most every 2 s while streaming). A read-only session cannot write this; it reports such messages as `interrupted` when reading.

### Startup checks

Opening an existing file runs `PRAGMA quick_check` (finds damaged pages and records, skips comparing every index with its table, so it stays fast as the history grows). The full `PRAGMA integrity_check` runs only when the stored schema version is older than this build's, that is right before a migration changes the schema (and on a new, empty file, where it costs nothing). A damaged file is moved aside as before.

### No history without a database file

If Sky falls back to an in-memory database (the file cannot be created or opened), settings still change for the session as before, but every conversation write fails with `storeReadOnly` ("history cannot be saved this session: <reason>") instead of keeping chats in RAM and losing them silently. The startup warning says that chat history is not saved. The same message prefix is used when the file is read-only (newer schema, write-protected file).

### Export

`export_conversation` writes through the native save dialog of the `files` feature and shares its one-dialog-at-a-time guard. The guard is taken before the export text is built, so a second export while a dialog is open fails at once without loading the conversation. Markdown: the active branch as a readable transcript (no reasoning, attachments named, images not embedded). JSON: everything, images as base64, tagged `{"format": "sky.conversation", "version": 1, ...}` for a later import.

### Not stored

Temporary chats never reach these commands. Secrets never enter the database.

### Frontend

- **Open chats.** `lib/sessions.ts` keeps every open chat in memory (its tree of turns, summary, running request, notices); one is shown. A reply keeps streaming and being saved while another chat is shown. Chats opened from the history are read with `get_conversation`.
- **Write queues.** `lib/chatPersistence.ts` gives each chat a serial queue, so the store sees create, append and update calls in order and the UI never waits for one. Partial reply text is saved at most every 2 s (`PERSIST_INTERVAL_MS`). A chat whose write failed is not written again; it stays in memory with a notice. Delete waits for the chat's queued writes and refuses a running chat; export waits for them too.
- **Provider fingerprint.** Each saved reply carries `{kind, host}` of the provider it was sent to inside the opaque `usage` JSON (no schema change), next to its `providerId`.
- **Opening a chat (`adoptDecision`).** Opening a chat switches back to the provider the chat was held with when that is safe: a local provider at the same host (or a chat without a stored fingerprint) is selected; a remote one only if the user approved it in this app run or it is already selected and allowed. Otherwise the selection stays and the chat asks "Continue with X?". A chat whose provider was removed, or an empty chat recorded with a remote provider, is not switched.
- **Held send (`sendConflict`, `HeldBanner`).** A message is not sent to a remote provider that the earlier messages were not held with (different provider, a provider that became remote, or a changed host), nor from a chat held with a remote provider to a local one. It stays unsent and `HeldBanner` offers "Continue with X" or "Start new chat". Continuing approves that provider at that host for this app run only (kept in memory, never stored); nothing is sent until the user sends again. The comparison uses the stored fingerprint, not the provider's current kind.
- **Temporary chats.** A temporary chat is a frontend flag: its writes are skipped in `chatPersistence`, it shows a "Temporary — not saved" badge, gets no automatic title, and is discarded when the user leaves it while idle.
- **Automatic titles.** After the first completed reply the same provider and model get a title request (`lib/title.ts`: instruction "Write a 3-6 word title…", at most 24 output tokens, `think: false`, 30 s timeout, cancellable). The answer is cleaned to one line of at most 60 characters; on failure or an empty answer the first line of the first user message is used. Stored through `set_auto_title`, which never overwrites a title the user set.
- **Branching UI.** Edit and regenerate add sibling turns (`lib/tree.ts`); a message with several versions shows a "‹ 2/3 ›" switcher in `MessageList`. Choosing a version moves the shown branch and persists the active leaf with `set_active_leaf`, so a restart shows the same version. Only the shown branch is sent to the model.
- **History panel.** `HistoryPanel.tsx` lists chats (pinned first), searches with a 200 ms debounce and renders snippets safely as `<mark>`, and offers rename, pin, delete with confirmation, and export as Markdown or JSON. Chats that exist only in memory (temporary, or not saved) are listed as such.
- **Export.** The panel calls `export_conversation` after the chat's queued writes ended. Markdown contains the shown (active) branch; JSON contains the whole tree.
- **Delete all chats** sits at the foot of the history panel, with an inline confirmation; it is locked while a reply runs. After the conversations are deleted, `delete_all_conversations` also removes Sky's own copies of the database (R-15): pre-migration backups `sky.db.pre-v<N>.bak`, databases moved aside as `sky.db.invalid-*` (`sky_store::purge_database_copies`), and the chats inside update snapshots (`sky_update::purge::purge_snapshot_databases`, which scrubs snapshots so a rollback still works without them). It returns `{ deleted, copiesDeleted, snapshotsCleaned, residue }`; a copy that cannot be cleaned does not fail the command but is named in `residue`, and the panel says that history may remain there.

## Consequences

- A conversation is on disk in plain SQLite, like the settings. Disk encryption is left to the operating system.
- Image-heavy conversations make the file grow. Deleting frees and zeroes the rows (`secure_delete`).
- Deleted words stay in the full-text index segments until they are merged. `delete_all_conversations` therefore runs the FTS5 `optimize` command on both indexes and then `VACUUM` (outside the transaction; both best effort, the deletion is already committed), so the file shrinks and the text leaves the index. `delete_conversation` runs `optimize` only while at most 5,000 messages remain, because `optimize` rewrites the whole index; above that the entries are dropped by FTS5's automatic merges over time.
- `secure_delete` and `VACUUM` are not a forensic guarantee: the rollback journal, file-system snapshots, backups and SSD wear levelling can keep copies. Disk encryption remains the operating system's job.
- Image loading (follow-up done 2026-12-21): `get_conversation` returns images that have a thumbnail without their bytes (`data` left out, `bytes` gives the size; `Store::conversation_outline`); images without a thumbnail keep their bytes because nothing else can be shown. `get_message_images(messageId)` returns one message's images with bytes. The chat window shows thumbnails at once and fetches the bytes of the shown branch's user messages right after the chat opens, because sending again, regenerating and editing need them; until they are there, those actions keep the draft and say that images are still loading, and a load error is shown and retried on the next attempt. Measured with 10 user messages of 4 images of 4.2 MB: opening went from 869 ms and 225 MB of JSON to 38 ms and 0.9 MB (store read plus serialisation, release build). Not reduced: the WebView still holds the shown branch's images once they are fetched. Other branches and the export are unaffected (the export reads the store directly).
- The commands are in the `conversations` feature module (ADR 0011); the permission set `feature-conversations` grants them.

## Known limits

- `get_conversation` loads every image of a chat at once (see the consequence above). Follow-up: a lazy image command.

## Addition: projects (2026-12-27)

A project is a named group of chats with instructions and an optional folder (migration 4: table `projects`, column `conversations.project_id`).

- **A chat is in at most one project.** Deleting the project sets `project_id` to null; chats are never deleted with it. *Delete all chats* keeps the projects.
- **Instructions are read at send time**, not copied into the chat: a change applies to the next message of every chat in the project. They follow the general system prompt in the same system message. The prompt stored with a conversation is still the one it started with (used by the export), so its limit covers both texts and the folder line.
- **No instructions, no request.** When a chat belongs to a project that could not be read, the message is not sent and the reason is shown, instead of an answer that ignores what the user set.
- **The folder is not a permission.** It is one line in the system message, sent only while tools are offered in that chat. Reading there still goes through the permission broker (ADR 0014). The path is absolute and without control characters, so it stays one line.
- **The first page of the chat list holds every chat of a project**, like pinned chats: a project would otherwise look emptier than it is once the history is longer than one page.
- Temporary chats are in no project.
- The JSON export of a chat does not name its project.
