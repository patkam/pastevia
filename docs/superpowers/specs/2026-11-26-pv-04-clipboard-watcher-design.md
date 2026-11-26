# PV-04 — Clipboard change detection (design)

## Intent

FR-05 (opt-in auto sync) needs to know when the user copies text. PV-04 adds a
watcher in the Rust core that reports each user copy, debounced, without
polling and without sending anything over the network. The sync engine will
consume it later.

## Goals

- Detect user copies on Windows with `AddClipboardFormatListener`
  (`WM_CLIPBOARDUPDATE`), as the architecture page requires. No polling.
- Debounce bursts: wait until the clipboard has been quiet for 150 ms, then
  read the text once and report it.
- Skip content marked by password managers: the format
  `ExcludeClipboardContentFromMonitorProcessing` is present, or
  `CanIncludeInClipboardHistory` / `CanUploadToCloudClipboard` holds a DWORD 0.
- The watcher can be stopped; stopping ends its threads.
- Unit tests with mocks for the debounce and skip logic; one `#[ignore]`d test
  against the real clipboard.
- `docs/verification/PV-04.md` with real results and limits.

## Non-goals

- No Tauri command, event, UI or setting. Nothing starts the watcher in the
  running app yet.
- No loop prevention for the app's own writes (sync engine).
- No macOS, Linux or mobile watcher, and no claim about them.

## Anti-goals

- Clipboard content must never appear in errors or logs.
- No busy loop or timer while the clipboard is idle.
- A user copying the same text twice must still be reported twice.

## Approaches

1. **`windows-sys` called directly — picked.** One Microsoft-maintained
   dependency covers both the listener and the password-manager format check.
   Stop by posting `WM_CLOSE` to the message-only window and joining the
   thread.
2. `clipboard-master` plus `windows-sys`. Wraps the listener, but the format
   check still needs `windows-sys`, so two dependencies for little less code.
3. Polling `GetClipboardSequenceNumber` on a timer. Rejected: the architecture
   page forbids polling on Windows and it breaks the CPU acceptance criterion.

The user picked approach 1, Rust module only, and filtering inside PV-04.

## Design

- **Native layer (Windows only, excluded from coverage like
  `clipboard/system.rs`).** A thread creates a message-only window, registers
  it with `AddClipboardFormatListener`, and blocks in `GetMessageW`. Each
  `WM_CLIPBOARDUPDATE` sends `()` into a channel. `WM_CLOSE` destroys the
  window and ends the loop. The same file provides a reader that returns
  `None` when a password-manager marker is present, else the text via the
  existing `SystemClipboard`.
- **Core logic (portable, unit-tested).** A debounce loop takes the receiver,
  the quiet period, a read function and a callback. After a signal it waits
  until no new signal arrives for the quiet period, then calls read once and
  passes `Some(text)` to the callback. It skips `None` and read errors without
  logging content. It returns when the channel closes.
- **Handle.** Starting returns a handle whose `stop` (also run on drop) posts
  `WM_CLOSE`, which closes the channel, and joins both threads.

## Left to the builder

- Exact module and type names, and how the read function is passed in.
- How the real-clipboard test waits for the callback (a bounded timeout).
