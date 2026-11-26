# PV-04 Clipboard Watcher Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Report each user copy on Windows, debounced and without polling, and skip content marked by password managers.

**Architecture:** A portable `watcher` module holds the debounce loop and the sensitivity rule, unit-tested with closures and channels. A Windows-only `watcher/win32.rs` runs a message-only window with `AddClipboardFormatListener` on its own thread and feeds `()` signals to the debounce loop on a second thread. A handle stops both.

**Tech Stack:** Rust 2024, `windows-sys` 0.61, existing `arboard`-backed `SystemClipboard`.

**Spec:** `docs/superpowers/specs/2026-11-26-pv-04-clipboard-watcher-design.md`

## Global Constraints

- Quiet period: 150 ms.
- No polling or timer while idle; the listener thread blocks in `GetMessageW`.
- Skip when format `ExcludeClipboardContentFromMonitorProcessing` is present, or `CanIncludeInClipboardHistory` or `CanUploadToCloudClipboard` holds DWORD 0.
- Clipboard content never appears in errors, panics or logs.
- No Tauri command, event or UI change. No network.
- Coverage stays at or above 95% lines (`cargo cov`); the Win32 file is excluded like `clipboard/system.rs`.
- No per-task commits: the branch is committed once at the end, after the user agrees (`/dev` phase 7).

## Review Focus

1. A burst of change signals (one copy writes several formats) gives exactly one callback.
2. Stop during a pending quiet period returns promptly and fires no callback.
3. Copying an image or other non-text, or a read error, is skipped without a panic.
4. The same text copied twice gives two callbacks.
5. The clipboard changes between the sensitivity check and the read: skip that read, the next signal covers it.

Lines 1–4 are pinned by Task 1 tests; line 5 by the sequence-number check in Task 2.

---

### Task 1: Portable debounce loop and sensitivity rule

**Files:**

- Create: `src-core/src/watcher.rs`
- Modify: `src-core/src/lib.rs` (add `pub mod watcher;`)

**Interfaces:**

- Consumes: `crate::clipboard::ClipboardError`.
- Produces:
  - `pub const QUIET: std::time::Duration` = 150 ms.
  - `pub fn debounce(rx: std::sync::mpsc::Receiver<()>, quiet: Duration, read: impl FnMut() -> Result<Option<String>, ClipboardError>, on_change: impl FnMut(String))` — blocks until `rx` disconnects. After a signal, waits until no signal arrives for `quiet` (`recv_timeout`); if the channel disconnects while waiting, returns without reading. Then calls `read` once; `Ok(Some(t))` goes to `on_change`, `Ok(None)` and `Err` are dropped silently.
  - `pub fn is_sensitive(exclude_present: bool, can_history: Option<u32>, can_cloud: Option<u32>) -> bool` — true when `exclude_present` or either value is `Some(0)`.

- [ ] **Step 1: Write the failing tests** in `watcher.rs` `mod tests`, using a short quiet period (20 ms) and a `Vec<String>` collected through the callback:
  - `burst_gives_one_read`: send 5 signals, drop sender; `read` counted once; callbacks `== ["a"]`.
  - `same_text_twice_reports_twice`: signal, sleep 60 ms, signal, drop; callbacks `== ["a", "a"]`.
  - `none_and_errors_are_skipped`: reads return `Ok(None)`, then `Err(ClipboardError::Empty)`, then `Ok(Some("b"))` across three spaced signals; callbacks `== ["b"]`.
  - `disconnect_while_waiting_skips_read`: send one signal and drop the sender at once; `read` never called; `debounce` returns.
  - `returns_when_channel_closes`: drop sender with no signals; returns, no read.
  - `sensitivity_rule`: `is_sensitive(true, None, None)`, `(false, Some(0), None)`, `(false, None, Some(0))` are true; `(false, None, None)` and `(false, Some(1), Some(1))` are false.
- [ ] **Step 2: Run** `cd src-core; cargo test watcher` — expected: compile error, `debounce` / `is_sensitive` not found.
- [ ] **Step 3: Implement** `QUIET`, `debounce`, `is_sensitive` as in Interfaces; add `pub mod watcher;` to `lib.rs`.
- [ ] **Step 4: Run** `cargo test watcher` — expected: 6 passed.

### Task 2: Win32 watcher with stop handle

**Files:**

- Modify: `src-core/Cargo.toml` — add
  `[target.'cfg(windows)'.dependencies] windows-sys = { version = "0.61", features = ["Win32_Foundation", "Win32_UI_WindowsAndMessaging", "Win32_System_DataExchange", "Win32_System_Memory", "Win32_System_LibraryLoader", "Win32_System_Threading"] }`
- Create: `src-core/src/watcher/win32.rs`
- Modify: `src-core/src/watcher.rs` — `#[cfg(windows)] mod win32; #[cfg(windows)] pub use win32::WindowsWatcher;`
- Modify: `src-core/.cargo/config.toml` — extend the `cov` ignore regex with `|watcher.win32\.rs$`, and the comment above it.

**Interfaces:**

- Consumes: `debounce`, `QUIET`, `is_sensitive` (Task 1); `SystemClipboard` and the `Clipboard` trait.
- Produces:
  - `pub struct WindowsWatcher` (holds the window handle and both `JoinHandle`s).
  - `WindowsWatcher::start(on_change: impl FnMut(String) + Send + 'static) -> Result<Self, ClipboardError>` — returns only after the window exists and the listener is registered; a failure there is `ClipboardError::Unavailable("watcher start failed")`.
  - `WindowsWatcher::stop(self)` — `PostMessageW(hwnd, WM_CLOSE)`, joins both threads. `Drop` does the same if `stop` was not called.

Decisions the implementer cannot infer:

- `WM_CLIPBOARDUPDATE` is sent to the window procedure, not returned by `GetMessageW`, so register a window class with its own procedure (`RegisterClassW`, parent `HWND_MESSAGE`). The procedure reaches the `Sender<()>` through a `thread_local!`.
- On `WM_CLOSE` from the message loop: `RemoveClipboardFormatListener`, `DestroyWindow`, leave the loop, drop the sender (this ends `debounce`).
- The read closure: take `GetClipboardSequenceNumber`; `OpenClipboard(null)`, check the three registered formats (`RegisterClipboardFormatW`, `IsClipboardFormatAvailable`, a DWORD via `GetClipboardData` + `GlobalLock`), `CloseClipboard`; if `is_sensitive` → `Ok(None)`; else read with `SystemClipboard`; if the sequence number changed meanwhile → `Ok(None)`.
- `OpenClipboard` failing (another app holds it) → `Ok(None)`; the next copy is reported.

- [ ] **Step 1: Write the ignored real-clipboard tests** in `win32.rs` (each `#[ignore = "uses the real system clipboard; run with cargo test -- --ignored"]`, saving and restoring the user's text like `clipboard/system.rs`):
  - `reports_a_copy`: start with a callback into an mpsc channel, `SystemClipboard` writes `"pv-04 ทดสอบ"`, `recv_timeout(2 s)` equals it; `stop()` returns.
  - `skips_excluded_content`: write with `arboard::Clipboard::set().exclude_from_monitoring().text(..)`; `recv_timeout(500 ms)` is `Err(Timeout)`.
  - `idle_uses_no_cpu`: start, read process CPU time with `GetProcessTimes`, sleep 2 s, read again; user+kernel delta < 20 ms.
- [ ] **Step 2: Run** `cargo test -- --ignored watcher` — expected: compile error, `WindowsWatcher` not found.
- [ ] **Step 3: Implement** the dependency, `win32.rs`, the re-export and the coverage regex.
- [ ] **Step 4: Run** `cargo test -- --ignored watcher` — expected: 3 passed. Then `cargo clippy --all-targets -- -D warnings` and `cargo cov` — expected: clean, ≥ 95% lines.

### Task 3: Verification record

**Files:**

- Create: `docs/verification/PV-04.md` (same layout as `docs/verification/PV-03.md`).

- [ ] **Step 1: Run every gate** from `AGENTS.md`: `pnpm lint`, `pnpm test`, `pnpm build`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo test -- --ignored watcher`, `cargo cov`.
- [ ] **Step 2: Write** `PV-04.md`: each command with the result read from its output, the four Notion acceptance items mapped to evidence, and limits: Windows only; not wired into the app; the app's own writes are reported too (sync engine will filter); a user copy made while another app holds the clipboard open may be missed.
- [ ] **Step 3: Run** `pnpm lint` again — expected: clean (Biome checks the new Markdown files too).
