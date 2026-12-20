# ADR 0030: Memory engine storage and retrieval

Status: accepted (2026-12-19)

## Context

Chapter 08 needs a local memory the user can see and control, with full-text and optional vector search, retention, backups and an optional document index. The settings database (`sky.db`, crate `sky-store`) already has versioned migrations and crash recovery. The integration plan reserved migration number 4 of that database for memory.

## Decision

1. **Separate database files, same machinery.** `memory.db` and `documents.db` get their own migration lists and are opened with the same recovering opener as `sky.db` (`sky_store::open_database`, generalised from the existing code, not duplicated). They do not use `sky.db` migration numbers.
   - Memory is backed up, exported and wiped as a unit; the settings database must not be dragged along, and a restore of memory must not roll back settings or chat history.
   - The document index is a rebuildable cache that can be large; it must not bloat memory backups and may simply be deleted when damaged.
   - No coupling to the migration order of other areas (chat history, permissions) and no merge conflicts on the shared migration array.
2. **No chat-history tables.** `conversation` memories carry an opaque conversation id and a summary. The chat layer owns conversations.
3. **Pure SQLite, no extension.** Full text with FTS5 (bundled with `rusqlite`), vectors as 8-bit quantised blobs scanned in Rust with a top-k heap. No `sqlite-vec` or other native extension: fewer moving parts per platform, one binary. A scan is linear; measured cost is in [PERFORMANCE.md](../PERFORMANCE.md). Revisit with an index when a data set needs it.
4. **Off by default, automatic capture separate.** `enabled`, `autoCapture`, `vectorSearch` and `documentsEnabled` are independent switches, all off.
5. **Credentials are refused, not trusted to a prompt.** A deterministic detector runs on every write path, including edits, imports, summaries and document chunks.
6. **Delete means delete.** `secure_delete` for tables and FTS5, WAL truncate after deletes, explicit statement that backups keep old data and an option to remove them.
7. **PDF parsing is isolated.** The release profile aborts on panic, so a parser bug inside the app would close it. PDFs are parsed by a helper process with a timeout and output cap; without it PDFs are skipped. Other formats are parsed in-process with size limits.
8. **Reuse `sky-permissions`.** Path resolution and untrusted-content framing come from that crate; this crate has no path policy of its own.
9. **Embedders are pluggable and honest.** The built-in embedder is lexical and says so. A semantic embedder implements the `Embedder` trait.

## Consequences

- The shell opens two more files and keeps up to three SQLite connections for memory.
- Planning documents that list "migration 4 = memory" in `sky-store` should instead list the memory crate's own migration lists.
- Vector search is O(n) per query; fine to roughly the sizes in the load report, an index is future work.
- Plain files on disk: protection at rest relies on disk encryption.
