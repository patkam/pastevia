# PV-03 — Main screen and manual paste (design)

## Intent

FR-01 and FR-04: give the user a main window where they can paste text from
the system clipboard, edit it, and copy it back, next to a placeholder device
area. This is the first UI path to the PV-02 `Clipboard` trait; sending to a
device comes later.

## Goals

- Mock device area: a hard-coded list labelled as simulated, no send action.
- A labelled text area, a "paste from clipboard" button and a "copy" button.
- Empty state (no text: copy disabled, hint shown) and error state (clipboard
  empty or unavailable, text too long) shown correctly.
- Keyboard use with native `button` and `textarea` elements.
- React Testing Library tests and Rust unit tests.
- `docs/verification/PV-03.md` with real results and limits.

## Non-goals

- No network send, device discovery or pairing.
- No clipboard change detection (PV-04).
- No macOS, Linux or mobile claims.

## Anti-goals

- Clipboard content must never appear in errors or logs.
- No IPC command beyond the two below may be callable from the webview.

## Approaches

1. **Tauri commands over the Rust `Clipboard` trait — picked.** Reuses PV-02,
   keeps one clipboard path for PV-04 and sync, and lets the IPC allowlist name
   exactly two commands.
2. `navigator.clipboard` in the webview. No IPC, but it bypasses the trait,
   may trigger WebView2 permission prompts, and the sync engine needs the Rust
   side anyway.

The user approved approach 1.

## Design

- Rust: commands `read_clipboard() -> Result<String, String>` and
  `write_clipboard(text: String) -> Result<(), String>`. Logic lives in
  functions taking `&mut impl Clipboard`, tested with `MemoryClipboard`.
  Errors are the fixed `ClipboardError` display strings.
- `write_clipboard` rejects text over 64 KiB (NFR-03) with a fixed message.
  (Builder's call, accepted with the design.)
- IPC allowlist: `tauri_build` `AppManifest` lists the two commands, and
  `capabilities/default.json` grants only those.
- UI calls `invoke` from `@tauri-apps/api/core`; tests mock it.
- Success uses `role="status"`, errors use `role="alert"`.
- Dev dependency `@testing-library/user-event` for keyboard tests.
  (Builder's call, accepted with the design.)

## Left to the builder

Exact UI text, mock device names, component split, test names.
