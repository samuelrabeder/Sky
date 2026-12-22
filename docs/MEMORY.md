# Memory and local documents

Status: **engine and app integration implemented and tested on Linux (chapter 08)**. Settings → Memory shows, adds, edits and deletes memories, and chats use them when memory is on. The document index is not reachable from the app yet. See [progress/memory-engine.md](progress/memory-engine.md) for the verified state.

`sky-memory` is a local, user-controlled memory for Sky. It is a library with no UI or Tauri dependency (`crates/sky-memory`). The app part is `apps/desktop/src-tauri/src/memory.rs` with the commands in `features/memory/`.

## In the app

- **Off by default.** Until the user turns memory on, looking at the page or chatting creates no file. The files are in `memory/` inside the app data folder.
- **Only the user adds memories.** Sky saves nothing from chats by itself (`autoCapture` has no switch in the app). Kinds offered: fact (`longTerm`), preference (pinned, so it is part of every request), project and temporary.
- **In a chat** the `chat` command puts the pinned and the matching memories in front of the newest user message, framed as untrusted data. It uses at most 800 tokens and only what the context plan leaves; below 200 tokens it adds nothing. The reply says how many memories were used. Temporary chats, chat titles and context summaries never use memory: the UI does not pass `memoryTokens` for them.
- **Cloud needs its own consent** (`allowRemote`, off). Without it the engine refuses to build a context for a request that leaves the computer. A provider that is not local counts as leaving, and so does an Ollama model whose name ends in `-cloud` or `:cloud`, because Ollama forwards those to its cloud service. This is a check of the name; a cloud model stored under another name is not recognised. With consent, memories pass the same secret redaction as the rest of the message.
- The block itself is not stored in the chat, but a reply can repeat a memory. Replies are part of the chat: if you continue it with a cloud provider, they are sent along like every earlier message.
- **Forgetting one memory** leaves it in the memory backups until they rotate; the page says so. **Delete everything** also removes the backups and the copies set aside after a damaged or newer database, and names what could not be deleted.
- Restoring a backup never turns `allowRemote` back on.

## What the user controls

| Control | Default | Effect |
|---|---|---|
| `enabled` | **off** | Master switch. Off: nothing is stored or recalled for the assistant. The user can still list, search, edit, delete, export and back up what exists. |
| `allowRemote` | **off** | Allows memories in requests that leave this computer. |
| `autoCapture` | off | Lets the assistant create memories on its own (origins `assistant` and `summary`). Off: only memories the user creates, confirms or imports. |
| `vectorSearch` | off | Computes and uses vectors (needs an embedder). Off: full-text search only. |
| `documentsEnabled` | off | Allows indexing of folders the user shared. |
| Retention per kind | see below | Days after the last edit after which unpinned memories are deleted. |
| Half-life per kind | see below | How fast the recency weight of a memory falls. |

Every memory has a visible origin (`user`, `assistant`, `summary`, `import`, `system`), creation and edit time, importance, an optional expiry and a pin. An audit trail (`events`) records created, edited, deleted, used-in-prompt, merged, expired and imported memories **without ever storing memory text**.

## The seven kinds

| Kind | Holds | Scope | Default retention | Default half-life |
|---|---|---|---|---|
| `shortTerm` | Recent working context | – | 2 days, at most 500 | 1 day |
| `longTerm` | Durable facts | – | none | 365 days |
| `conversation` | Summaries and facts of one conversation | conversation id | 180 days | 30 days |
| `project` | Notes about a project | project id | none | 180 days |
| `preference` | Stable preferences, one `subject` each | – | none | none |
| `application` | How an application is used | application id | 365 days | 90 days |
| `temporary` | Scratch notes | – | RAM only, gone when Sky closes | 1 day |

`scope` is an opaque string. `conversation` memories do not reference the chat-history tables; they only carry the conversation id the chat layer gives them.

## Storage and migrations

- `memory.db` (all kinds except `temporary`) and `documents.db` (the document index) in the app data folder, plus `backups/`.
- Both files use the opener of `sky-store` (versioned migrations, newer-file read-only mode, corrupt files moved aside, in-memory last resort) with their **own** migration lists (`crates/sky-memory/src/schema.rs`). They do not use numbers of the settings database (see [ADR 0030](adr/0030-memory-engine.md)).
- SQLite runs in WAL mode with `secure_delete` on, and the full-text index with FTS5 `secure-delete`, so deleted text is overwritten, not left in free pages or index segments. After a delete the write-ahead log is folded into the main file and truncated.

## Search and scoring

Full-text search (FTS5, `unicode61` with diacritics folded: "Käse" finds "kase") plus optional vector similarity. Query text is turned into quoted terms, so it can never act as FTS syntax.

```
text      = 0.5 · share of query words found (last word also as prefix) + 0.5 · bm25 relative to the best hit
vector    = (cos − floor) / (1 − floor)        floor 0.15 (lexical embedder) or 0.30 (semantic)
relevance = w·vector + (1 − w)·text            w 0.4 (lexical) or 0.6 (semantic); only the available part if one is missing
recency   = 0.3 + 0.7 · 0.5^(age / half-life)  pinned or half-life 0: 1; age from the later of last edit and last use
importance= 0.7 + 0.6 · importance             importance 0…1, default 0.5
usage     = min(1.15, 1 + 0.05 · ln(1 + uses))
score     = relevance · recency · importance · usage / (1.3 · 1.15)      in [0, 1]
```

`search` returns the breakdown per hit so the UI can explain a ranking. Old memories are never ranked to zero (recency ≥ 0.3).

### Embeddings

`Embedder` is a trait. The built-in `HashingEmbedder` is offline and needs no model, but it only measures word and sub-word overlap: it tolerates typos and word forms ("keyboad shortcuz" finds "keyboard shortcuts") and does **not** know that "car" and "automobile" mean the same. It reports `is_semantic() == false`. Real semantic search needs an embedding model behind the trait, for example one served by Ollama; that adapter is not written yet.

Vectors are stored with the id of the model that produced them and only compared with vectors of the current model. After a model change `reindex_embeddings` recomputes them (cancellable). Vectors are stored as 8-bit values plus a scale (a quarter of the size of `f32`); the top-10 overlap with exact cosine is measured in the load tests.

## Duplicates and conflicts

- **Duplicate**: same normalised text, or nearly the same topic words (Jaccard ≥ 0.8) with the same negations and numbers. Policy per add: `skip` (default, reports the existing memory), `merge` (refreshes it) or `keepBoth`.
- **Conflict**: same kind, scope and `subject` with different text, or nearly the same words (Jaccard ≥ 0.5) where a negation or a number differs ("I like tea" / "I do not like tea", "standup at 10" / "at 11"). Conflicts are listed for the user. Resolving marks the loser `superseded`: it stays visible and can be reactivated, but is never recalled.
- Candidates come from the full-text index (memories that share a word), so paraphrases that share no word are not found. These are heuristics; a conflict is a question for the user, never an automatic decision. Temporary memories are not checked for conflicts.

## What is never stored automatically

Credentials and obvious identifiers are detected before storing (`sensitive.rs`): private key blocks, well-known API key formats, labelled secrets and passwords ("password: …", "Passwort ist …"), bearer tokens, JSON web tokens, passwords in URLs, payment card numbers (Luhn), IBANs (mod 97), US social security numbers and long high-entropy tokens.

| Origin | Text with such a value |
|---|---|
| `assistant`, `import`, `system` | Refused (`Sensitive`, kinds only, never the value) |
| `summary` | Stored with the value replaced by `[redacted: <kind>]` |
| `user` | Refused unless the user confirms (`confirmSensitive`) |

Not detected: free-form sensitive facts (health, religion, politics), names, addresses, e-mail addresses, phone numbers, one-time codes and secrets in unknown formats. The same detector runs on every document chunk and on edits and imports.

## Summaries and context

- `compress_context` fits a long conversation into a token budget: the newest turns stay verbatim, older ones become one summary.
- `summarize_conversation` stores one summary memory per conversation (refreshed, never duplicated); needs `enabled` and `autoCapture`.
- `ExtractiveSummarizer` works offline by picking the most informative sentences. It does not rewrite text; implement `Summarizer` with a model call for abstractive summaries.
- `build_context` returns the block for a prompt: pinned memories first, then the best matches within a token budget, framed with `sky-permissions`' untrusted-content frame (random boundary token, "data, not instructions"). Each included memory counts as used and is logged.

## Backup, restore, crash recovery

- `create_backup` writes a compacted copy with `VACUUM INTO` through a separate read-only connection (the live database stays usable), verifies it with `integrity_check`, then renames it into place. Old backups are rotated (`backupKeep`, default 5). Automatic backups follow `autoBackupHours` (default 24, `0` = off) and are skipped while memory is empty.
- `restore_backup(name)` verifies the file, writes a safety copy of the current state (`prerestore-*`), then restores through SQLite's backup API.
- Commits are atomic (WAL). A killed process loses nothing that was committed (tested with `SIGKILL` during writes on Linux). If `memory.db` itself is damaged, `sky-store` moves it aside (`memory.db.invalid-<time>`) and the newest verified backup is restored, with a warning for the user; without a backup memory starts empty and the damaged file is kept.
- A database written by a newer Sky opens read-only and is never written.
- **Backups keep deleted memories** until they are rotated out. "Forget everything" can delete the backups too (`ForgetOptions.backups`, default on).

## Export and import

`export_to_path` (or `export_to_writer`) writes one JSON file (`sky-memory-export`, version 1; no vectors, no temporary memories) through a temporary file and an atomic rename. `import_from_path` validates every entry like a new memory (credentials are skipped and counted), never overwrites a newer local edit, folds duplicates, refuses files over 256 MB and files from a newer export version, and applies everything in one transaction. Export works while memory is off.

## Documents (optional local RAG)

PDF, Markdown, TXT, DOCX, CSV and source code, from folders the user explicitly shared (`grant_folder`, after `documentsEnabled`).

- Every file path goes through `sky-permissions`' `PathPolicy`: it must stay inside the shared folder, credential stores (`.ssh`, `.aws`, `.env`, key files, browser profiles, Sky's own data, …) are refused, symlinks are never followed, hidden files and folders and `node_modules`/`target`/`.git`/… are skipped. A folder that was swapped for a symlink after sharing is refused. Drive roots, Sky's data folder and overlapping folders cannot be shared.
- Chunks that contain credentials are not stored; the file record says how many were dropped.
- PDF parsing runs in a **separate process** (`sky-extract`, or the app executable re-entered through `extract_helper_main`) fed through stdin, with a 60 s timeout and a 32 MB output cap. Without a helper, PDF files are skipped with an explanation. DOCX is parsed in-process with archive and XML size limits (zip-bomb tested).
- Limits: 10 MB per file (PDF 50 MB, DOCX 30 MB), 50 000 files per run, 24 directory levels. No OCR (scanned PDFs without a text layer give nothing), no encrypted PDFs, no legacy `.doc`/`.xls`/`.ppt`, no images.
- Incremental: unchanged files (size and modification time) are not read; changed files are re-chunked in one transaction per file; deleted files are removed. Cancel and crashes keep everything finished so far.
- Un-sharing a folder deletes everything indexed from it. The index is a cache in its own file; it is not backed up.
- Retrieved text is framed as untrusted file content before it can reach a model.

## Resources

`MemoryEngine::footprint()` reports the embedder's resident bytes and SQLite's allocations; `trim_memory()` shrinks SQLite caches and calls `Embedder::unload`. The built-in embedder holds no model. Measured numbers: [PERFORMANCE.md](PERFORMANCE.md).

## Not done

Import, backups and restore in the app (engine only), sharing document folders in the app, automatic capture, an Ollama embedding adapter, the `sky-resources` reporter, passphrase-encrypted exports, encryption at rest (SQLite files are plain; the operating system's disk encryption is the protection), OCR, semantic duplicate detection without shared words, and runs on Windows and macOS.
