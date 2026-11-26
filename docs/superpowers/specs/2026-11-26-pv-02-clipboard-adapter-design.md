# PV-02 — Clipboard adapter (design)

## Intent

FR-01: read and write plain text on the system clipboard without corrupting
Thai, other Unicode, or multi-line text. This is the base layer that later
tasks (PV-03 manual paste UI, PV-04 change detection, sync engine) call.

## Goals

- A Rust trait for reading and writing clipboard text, so callers and tests do
  not depend on a platform API.
- A Windows implementation of that trait.
- An in-memory mock for unit tests of later modules.
- Tests: mock tests, error mapping, and one real-clipboard round trip on
  Windows (Thai, emoji, `\n` and `\r\n` multi-line).
- `docs/verification/PV-02.md` with real test output and known limits.

## Non-goals

- No Tauri IPC command and no capability change (PV-03 adds the UI path).
- No clipboard change detection (PV-04).
- No filtering of password-manager content formats (PV-04, PV-12).
- No 64 KiB / message validation (protocol layer, PV-06).
- No macOS, Linux or mobile implementation; nothing is claimed for them.

## Anti-goals

- Clipboard content must never appear in error messages, logs or panics.

## Approaches

1. **arboard behind a trait — picked.** Called directly from Rust, needs no
   `AppHandle`, so the real round trip is testable with `cargo test`. Exposes
   no clipboard API to JavaScript, which keeps the IPC allowlist small. Mobile
   needs a second implementation later; the trait allows that.
2. tauri-plugin-clipboard-manager. Built-in mobile support, but it needs an
   `AppHandle`, is hard to test outside the running app, and adds a JS API
   that must be locked down by permissions. On desktop it uses arboard
   internally anyway.

The user picked approach 1.

## Design

New module `src-tauri/src/clipboard.rs`, exported from `lib.rs` as
`pub mod clipboard`.

- `trait Clipboard { fn read_text(&mut self) -> Result<String, ClipboardError>;
  fn write_text(&mut self, text: &str) -> Result<(), ClipboardError>; }`
  (`&mut self` because arboard's methods take `&mut self`.)
- `enum ClipboardError { Empty, Unavailable(&'static str) }` with `Display`.
  `Empty` = no text on the clipboard. `Unavailable` carries only a fixed
  reason label, never the arboard description, so content cannot leak.
- `SystemClipboard` wraps `arboard::Clipboard`; `SystemClipboard::new()`
  returns `Result<Self, ClipboardError>`.
- `MemoryClipboard` (`#[cfg(test)]`) stores `Option<String>`; reading empty
  returns `ClipboardError::Empty`.
- The real round-trip test is `#[ignore]` because it overwrites the user's
  clipboard; it saves and restores the previous text, best effort. Run with
  `cargo test -- --ignored` on Windows and record the result.

## Left to the builder

Exact arboard version (current stable), the fixed reason labels, test names.
