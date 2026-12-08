# PV-23 Opt-in Clipboard History Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Received history is off by default and keeps items for 1, 7 or 30 days, as the user picks.

**Architecture:** The settings default flips and gains `history_days`; `History` carries its maximum age; two new Tauri commands read and set the days; the settings screen gains a select.

**Tech Stack:** Rust (Tauri 2, rusqlite, serde), React/TS (Vitest), pnpm, Biome.

**Spec:** `docs/superpowers/specs/2026-12-08-pv-23-opt-in-history-design.md`

## Global Constraints

- No comments in code or config (AGENTS.md).
- Allowed days: `[1, 7, 30]`; default 7. Item cap stays `HISTORY_CAP = 50`.
- Settings key stays `history_off`; its default becomes `true`.
- Error code for a bad value: `invalid history days`.
- No commits until phase 7 of `/dev`; the base is `e719406`.
- Coverage stays ≥ 95 % lines in `pnpm test` and `cargo cov`.

## Review Focus

- A settings file written by the received-history build (`"history_off":false`, no `history_days`) keeps history on with 7 days. Test in Task 1.
- A settings file with `history_days: 2` keeps its name, paused list and language. Test in Task 1.
- Shortening the days drops stored rows older than the new limit at once. Test in Task 2.
- Setting days while no history file is attached (keystore failed) does not panic and returns an error. Test in Task 2.
- The select is disabled while history is off, so days cannot be changed for a feature that is off. Test in Task 4.

---

### Task 1: Settings default and `history_days`

**Files:**

- Modify: `src-core/src/settings.rs`

**Interfaces:**

- Produces: `Settings.history_off: bool` (default `true`), `Settings.history_days: u8` (default 7); `settings::load` maps a `history_days` outside `crate::history::HISTORY_DAYS` to 7.
- Consumes: `crate::history::HISTORY_DAYS: [u8; 3]` (Task 2 adds it; add the constant in this task if Task 2 is not done yet).

- [ ] **Step 1: Write failing tests** in `settings.rs` tests: rename `history_is_on_unless_turned_off` to `history_is_off_unless_turned_on`:

```text
load(missing file).history_off == true
Settings::default().history_off == true
load(file without history_off key).history_off == true
load(file with "history_off":false).history_off == false
load(file with "history_off":false).history_days == 7
load(file with "history_days":30).history_days == 30
load(file with "name":"PC-1","history_days":2).history_days == 7 and .name == Some("PC-1")
```

- [ ] **Step 2: Run** `cargo test settings::` in `src-core`. Expected: the new assertions fail.
- [ ] **Step 3: Implement.** Replace `#[derive(Default)]` on `Settings` with a manual `Default`; `#[serde(default = "...")]` for `history_off` (true) and `history_days` (7); in `load`, after the filter, set `history_days = 7` when not in `HISTORY_DAYS`.
- [ ] **Step 4: Run** `cargo test settings::`. Expected: pass. Close with `task-done-checked`.

### Task 2: `History` age and `Inbox::set_history_days`

**Files:**

- Modify: `src-core/src/history.rs`, `src-core/src/sync.rs`

**Interfaces:**

- Produces: `pub const HISTORY_DAYS: [u8; 3] = [1, 7, 30]`; `pub const BAD_DAYS: &str = "invalid history days"`; `pub fn days_input(days: u8) -> Result<u8, String>`; `History::set_days(&mut self, days: u8, now: u64) -> Result<(), HistoryError>`; `Inbox::set_history_days(&self, days: u8) -> Result<(), HistoryError>`.
- Removes: `HISTORY_MAX_AGE` (replaced by the stored age, 7 days on `open`).

- [ ] **Step 1: Write failing tests.**

```text
history.rs:
  days_input(1|7|30) == Ok(same); days_input(0|2|31) == Err("invalid history days")
  set_days_one_drops_rows_older_than_a_day: push at T0, push at T0+2d; set_days(1, T0+2d); load(T0+2d) == [newest only]
  set_days_thirty_keeps_a_week_old_row: push at T0; set_days(30, T0+8d); load(T0+8d) has 1 row
  open_defaults_to_seven_days: push at T0; load(T0+8d) is empty
sync.rs:
  inbox_history_days_prunes_the_file: attach on, push "a"; set_history_days(1) == Ok; a new Inbox attached to the same file still lists "a" (same day)
  inbox_history_days_without_a_file_is_an_error: Inbox::new(..).set_history_days(7) == Err(HistoryError)
```

- [ ] **Step 2: Run** `cargo test history::` and `cargo test sync::`. Expected: compile errors or failures on the new names.
- [ ] **Step 3: Implement.** `History` gains `max_age: u64` (seconds); `prune` uses it. `set_days` sets `u64::from(days) * 86_400` and calls `prune(now)`. `Inbox::set_history_days` locks `stored()`, calls `set_days(days, unix_now())` on the attached history, `Err(HistoryError)` when none.
- [ ] **Step 4: Run** both test filters. Expected: pass. Close with `task-done-checked`.

### Task 3: Commands, start-up and permissions

**Files:**

- Modify: `src-core/src/lib.rs`, `src-core/build.rs`, `src-core/capabilities/default.json`, `src-core/src/commands.rs` (capability test list)

**Interfaces:**

- Consumes: Task 1 settings fields, Task 2 `days_input`, `Inbox::set_history_days`.
- Produces: commands `history_days() -> u8` (from `SettingsStore::get()`), `set_history_days(days: u8) -> Result<(), String>`.

- [ ] **Step 1: Write the failing test.** Add `"history-days"` and `"set-history-days"` to the list in the capability test in `commands.rs`.
- [ ] **Step 2: Run** `cargo test commands::`. Expected: fails on `history-days`.
- [ ] **Step 3: Implement.** `set_history_days`: `days_input(days)?`, `store.update(|s| s.history_days = days)?`, then `inbox.set_history_days(days)` with an `Err` mapped to `HISTORY_UNAVAILABLE`. At start, call `h.set_days(saved.history_days, now)` before `inbox.attach`. Register both in `generate_handler!`, `build.rs` and `allow-history-days`, `allow-set-history-days` in `default.json`.
- [ ] **Step 4: Run** `cargo test`. Expected: all pass. Close with `task-done-checked`.

### Task 4: UI select

**Files:**

- Modify: `src-app/Incoming.tsx`, `src-app/i18n.ts`, `src-app/App.test.tsx`

**Interfaces:**

- Consumes: commands `history_days`, `set_history_days { days }`.

- [ ] **Step 1: Write failing tests** in `App.test.tsx` (default handler `history_days: () => 7`):

```text
history days select shows 7 and offers 1, 7, 30
choosing 30 calls set_history_days { days: 30 } and shows 30
select is disabled when history_enabled returns false
set_history_days rejecting "invalid history days" shows an alert
```

- [ ] **Step 2: Run** `pnpm test`. Expected: the four fail.
- [ ] **Step 3: Implement.** In `HistorySetting`, load days with `history_days`; a labelled `<select>` (`m.historyDays`) with options `m.days1`, `m.days7`, `m.days30`, `disabled={!on}`; errors reuse `error` and `explain(..., fallback: "historyFailed")`. Copy:
  - th: `keepHistory: "เก็บข้อความที่ได้รับ"`, `keepHistoryHint: "ปิดไว้เป็นค่าเริ่มต้น เก็บแบบเข้ารหัสบนเครื่องนี้ สูงสุด 50 รายการ ปิดแล้วจะลบที่เก็บไว้ทั้งหมด"`, `historyDays: "เก็บไว้"`, `days1: "1 วัน"`, `days7: "7 วัน"`, `days30: "30 วัน"`, and `"invalid history days"` explained as `"จำนวนวันไม่ถูกต้อง"`.
  - en: `"Keep received text"`, `"Off by default. Encrypted on this device, at most 50 items. Turning it off deletes what was kept."`, `"Keep for"`, `"1 day"`, `"7 days"`, `"30 days"`, `"Invalid number of days"`.
- [ ] **Step 4: Run** `pnpm test`, then `pnpm lint`. Expected: pass, coverage ≥ 95 %. Close with `task-done-checked`.

### Task 5: Verification record

**Files:**

- Create: `docs/verification/PV-23.md`

- [ ] **Step 1:** Run every gate in AGENTS.md (`pnpm lint`, `pnpm test`, `pnpm build`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo cov`), one command at a time, and read each result line.
- [ ] **Step 2:** Write `PV-23.md` following `received-history.md`: what changed, the gate table with real results, which test covers each acceptance criterion ("no content in logs" = the no-print test in `lib.rs`), and **not verified**: Android, iOS, installed Windows build, the owner's UI run.
- [ ] **Step 3:** `pnpm exec biome format --write docs/verification/PV-23.md`, check the diff is whitespace only, run `pnpm lint`.
