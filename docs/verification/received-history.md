# Received history — verification

Date: 2026-12-08. Branch `received-history`. Spec:
`docs/superpowers/specs/2026-12-08-received-history-design.md`.

## Gates run on Windows (owner's PC)

| Gate                                                               | Result                                                 |
| ------------------------------------------------------------------ | ------------------------------------------------------ |
| `pnpm lint`                                                        | pass, 105 files                                        |
| `pnpm test`                                                        | 111 passed; lines 100 %, branches 99.34 %              |
| `pnpm build`                                                       | pass                                                   |
| `cargo fmt --check`                                                | pass                                                   |
| `cargo clippy --all-targets -- -D warnings`                        | pass                                                   |
| `cargo test`                                                       | 311 passed, 0 failed, 12 ignored                       |
| `cargo cov`                                                        | lines 97.23 %; `history.rs` 98.99 %, `sync.rs` 91.38 % |
| `cargo clippy --target aarch64-linux-android --lib -- -D warnings` | pass (bundled SQLite builds with the NDK)              |

Tests cover: sealed rows hold neither sender name nor text in clear, a
different key reads nothing and drops the rows, 7-day and 50-item pruning,
reopen, clear, history off deletes the file content and stops writing,
settings default on, UI clear button and settings switch.

## Owner's run on Windows (2026-12-08)

The owner ran `pnpm tauri dev` from `main` at `6392011` on their PC and
reported that every step passed:

- text received from a paired device stays in the list after closing and
  reopening the app, in the same order;
- the clear button empties the list, and it stays empty after a restart;
- with "keep received text for 7 days" off, new text shows but is gone after
  a restart; the switch turned back on.

## Not verified

- iOS build (`rusqlite` bundled on `aarch64-apple-ios`): not run
  at the time, because GitHub billing blocked iOS CI. It passed in CI on
  2026-12-23 at commit `d5a8d9f`.
- An installed (bundled) Windows build: only the `pnpm tauri dev` build was
  run.
- Received history on the iPhone: needs a new iOS build.
