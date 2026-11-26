# PV-02 Clipboard Adapter Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A `Clipboard` trait for plain-text read/write, a Windows implementation on arboard, and an in-memory mock, with tests.

**Architecture:** One module `src-tauri/src/clipboard.rs`, exported as `pub mod clipboard` from `lib.rs`. No IPC, no capability change.

**Tech Stack:** Rust 2024, arboard 3.7 (`default-features = false`, text only).

**Spec:** `docs/superpowers/specs/2026-11-26-pv-02-clipboard-adapter-design.md`

## Global Constraints

- Clipboard content never appears in error messages, `Display`, logs or panics.
- No Tauri command, no change to `capabilities/default.json`.
- Gates: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, plus `pnpm lint`, `pnpm test`, `pnpm build` (AGENTS.md).
- No commits during tasks; commit happens only after the user says yes in the finish step.

## Review Focus

1. Thai with combining marks (`กำ`, `ที่`) and emoji outside the BMP (`😀`) must round-trip byte-exact — covered by mock and real tests.
2. `\r\n` and `\n` line endings must come back unchanged on Windows — real test asserts both.
3. Empty clipboard or non-text content must give `ClipboardError::Empty`, not a panic — error-mapping test.
4. Clipboard held by another process must give `Unavailable`, not a panic — error-mapping test (`ClipboardOccupied`).
5. arboard `Unknown { description }` must not leak its description into our error — error-mapping test asserts the `Display` text is the fixed label.

---

### Task 1: Trait, error type, mock, error mapping

**Files:**

- Create: `src-tauri/src/clipboard.rs`
- Modify: `src-tauri/src/lib.rs` (add `pub mod clipboard;`)
- Modify: `src-tauri/Cargo.toml` (add `arboard = { version = "3.7", default-features = false }`)

**Interfaces:**

- Produces:
  - `pub trait Clipboard { fn read_text(&mut self) -> Result<String, ClipboardError>; fn write_text(&mut self, text: &str) -> Result<(), ClipboardError>; }`
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub enum ClipboardError { Empty, Unavailable(&'static str) }` with `Display` (`Empty` -> `"clipboard has no text"`, `Unavailable(r)` -> `"clipboard unavailable: {r}"`) and `std::error::Error`.
  - `fn map_error(err: arboard::Error) -> ClipboardError` (private): `ContentNotAvailable` -> `Empty`; `ClipboardOccupied` -> `Unavailable("occupied")`; `ClipboardNotSupported` -> `Unavailable("not supported")`; `ConversionFailure` -> `Unavailable("conversion failure")`; anything else -> `Unavailable("unknown")`.
  - `#[cfg(test)] pub struct MemoryClipboard { text: Option<String> }` with `Default`, implementing `Clipboard`.

- [ ] **Step 1: Write failing tests in `#[cfg(test)] mod tests` of `clipboard.rs`**

```rust
const SAMPLES: &[&str] = &["สวัสดีครับ กำลังทดสอบ ที่นี่", "line 1\nline 2", "line 1\r\nline 2\r\n", "😀 emoji", ""];

#[test]
fn memory_clipboard_round_trips_unicode_and_multiline() {
    let mut cb = MemoryClipboard::default();
    for s in SAMPLES { cb.write_text(s).unwrap(); assert_eq!(cb.read_text().unwrap(), *s); }
}

#[test]
fn memory_clipboard_empty_read_is_empty_error() {
    assert_eq!(MemoryClipboard::default().read_text(), Err(ClipboardError::Empty));
}

#[test]
fn maps_arboard_errors_without_leaking_description() {
    assert_eq!(map_error(arboard::Error::ContentNotAvailable), ClipboardError::Empty);
    assert_eq!(map_error(arboard::Error::ClipboardOccupied), ClipboardError::Unavailable("occupied"));
    let e = map_error(arboard::Error::Unknown { description: "secret-123".into() });
    assert_eq!(e, ClipboardError::Unavailable("unknown"));
    assert!(!e.to_string().contains("secret-123"));
}
```

- [ ] **Step 2: Run** `cargo test clipboard` in `src-tauri` — expect compile failure (items not defined).
- [ ] **Step 3: Implement** the Interfaces items above. Add `pub mod clipboard;` to `lib.rs` and the arboard dependency.
- [ ] **Step 4: Run** `cargo test clipboard` — expect 3 passed.

### Task 2: Windows `SystemClipboard` and real round trip

**Files:**

- Modify: `src-tauri/src/clipboard.rs`
- Create: `docs/verification/PV-02.md`

**Interfaces:**

- Consumes: `Clipboard`, `ClipboardError`, `map_error` from Task 1.
- Produces: `pub struct SystemClipboard { inner: arboard::Clipboard }`, `pub fn new() -> Result<Self, ClipboardError>`, implementing `Clipboard` via `get_text` / `set_text` with `map_err(map_error)`.

- [ ] **Step 1: Write the ignored real test**

```rust
#[test]
#[ignore = "overwrites the real system clipboard; run with cargo test -- --ignored"]
fn system_clipboard_round_trips_unicode_and_multiline() {
    let mut cb = SystemClipboard::new().unwrap();
    let saved = cb.read_text().ok();
    for s in SAMPLES.iter().filter(|s| !s.is_empty()) {
        cb.write_text(s).unwrap();
        assert_eq!(cb.read_text().unwrap(), *s);
    }
    if let Some(prev) = saved { let _ = cb.write_text(&prev); }
}
```

(Empty string skipped: how Windows stores an empty `CF_UNICODETEXT` is not part of FR-01.)

- [ ] **Step 2: Run** `cargo test -- --ignored system_clipboard` — expect compile failure.
- [ ] **Step 3: Implement** `SystemClipboard`.
- [ ] **Step 4: Run** `cargo test -- --ignored system_clipboard` — expect 1 passed. Run `cargo test` — expect the ignored test listed as ignored, others pass.
- [ ] **Step 5: Write `docs/verification/PV-02.md`**: library decision (arboard vs plugin, one paragraph), each gate command with its real result, the ignored-test result, and limits (Windows only; text only; no change detection; no sensitive-format filtering; best-effort clipboard restore loses non-text content).
- [ ] **Step 6: Run all gates** from Global Constraints and record output.
