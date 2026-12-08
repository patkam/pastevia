# Received history — Design

Date: 2026-12-08. Source: owner feedback ("received is not kept after the app
is closed and opened again"). Notion ticket: not yet assigned. Owner
decisions (this session): SQLite, 50 items / 7 days, on by default with a
switch to turn it off and a clear button, AGENTS.md rule changed.

## Intent

Text received from paired devices lives only in the in-memory `Inbox` and is
lost when the app closes. Keep it on disk, encrypted, for a short time.

## Goals

1. Received texts are stored in an SQLite file `history.db` in the app data
   folder, newest first, at most 50 items, none older than 7 days.
2. Each row's sender name and text are sealed with AES-256-GCM (`ring`), a
   random 96-bit nonce per row, fixed associated data `pastevia-history-v1`.
   Only `received_at` (Unix seconds) is stored in clear, for pruning.
3. The key is derived with HKDF-SHA256 from the device identity secret
   (already kept in the OS keystore) with the info label
   `pastevia history key v1`. No key is stored on disk. A new identity makes
   old rows unreadable; unreadable rows are deleted when loaded.
4. On start the `Inbox` is filled from the history file.
5. Settings gain `history_off` (default `false`, so history is on).
   Turning history off deletes every stored row and stops writing; the
   in-memory list stays until the app closes.
6. A "Clear" button in the received list empties the list and the file.
7. `INBOX_CAP` becomes 50 so the in-memory list matches what is stored.
8. Commands: `history_enabled`, `set_history`, `clear_incoming`, each with
   its own permission.

## Non-goals

- Storing copied or sent text (forbidden by AGENTS.md).
- Search, export, or sync of history between devices.
- Migration of the file format (versioned by the associated data label).

## Anti-goals

- Clipboard text or sender names in clear on disk, in logs or in errors.
- A history failure blocking receive: if the file cannot be opened or
  written, receive works as before with memory only.

## Design

- `history.rs`: `History::open(path, key)`, `push(from, text, at)`,
  `load(now) -> Vec<(from, text)>` (prunes by age and count, drops rows that
  do not open), `clear()`. `history_key(identity_secret) -> [u8; 32]`.
  Pure logic tested with a temp file and fixed clocks.
- `Inbox` gains an optional `History`: `push` writes through it when
  enabled; `clear` empties both.
- Dependency: `rusqlite` with `bundled` (builds SQLite from source on every
  platform, so no system library is needed on Windows, Android or iOS).

## Verification

Unit tests for sealing, wrong key, pruning, ordering, clear, settings default
and the UI switch and button; all AGENTS.md gates. Android, iOS and
two-machine runs are reported as **not verified** unless run.
