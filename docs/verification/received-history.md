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

## Not verified

- iOS build (`rusqlite` bundled on `aarch64-apple-ios`): iOS CI is blocked by
  GitHub billing; not run.
- The installed Windows app keeping received text across a real restart:
  not run.
