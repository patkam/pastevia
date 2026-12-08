# PV-24 History Search & Favorites Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Search the received list, mark favorites that the 50-item cap does
not push out, and delete single items in memory and on disk.

**Architecture:** `History` gains a `fav` column and row ids; `Inbox` keeps the
row id per item and gains `remove` and `favorite`; two new Tauri commands; the
UI filters in place and shows star and delete buttons per item.

**Tech Stack:** Rust (rusqlite, Tauri 2), React/TS, Vitest, Biome.

**Spec:** `docs/superpowers/specs/2026-12-08-pv-24-history-search-favorites-design.md`

## Global Constraints

- No comments in code or config (AGENTS.md).
- Expiry applies to every row; the 50 cap (`HISTORY_CAP`) applies to non-favorites only.
- `FAV_CAP = 50`; the 51st favorite is refused with `favorite limit`.
- Unknown item id is refused with `item not found`.
- A history write failure surfaces as `history unavailable`.
- No text or sender in logs or errors.
- Coverage ≥ 95% for `pnpm test` and `cargo cov`.
- No commits before phase 7 (/dev).

## Review Focus

- Thai text whose SARA AM is stored decomposed (`ํ` + `า`) must match a query typed with `ำ`: NFC does not compose these, so search folds with `normalize("NFKC")` (deviation from the spec's NFC, same intent). Test in Task 4.
- A query of only spaces shows the whole list. Test in Task 4.
- An older `history.db` without `fav` opens and keeps its rows. Test in Task 1.
- A disk failure on delete or favorite leaves memory unchanged. Test in Task 2.
- Deleting an id that the poll already dropped gives `item not found`, not a crash. Test in Task 2.

---

### Task 1: History rows carry id and favorite flag

**Files:**

- Modify: `src-core/src/history.rs`

**Interfaces:**

- Produces:
  - `pub struct Row { pub id: i64, pub from: String, pub text: String, pub fav: bool }` (derive `Debug, PartialEq, Eq`; Debug must not print `text`, as `Incoming` does)
  - `History::push(&self, from: &str, text: &str, at: u64) -> Result<i64, HistoryError>` (returns `last_insert_rowid`)
  - `History::load(&self, now: u64) -> Result<Vec<Row>, HistoryError>` (newest first)
  - `History::delete(&self, id: i64) -> Result<(), HistoryError>`
  - `History::set_fav(&self, id: i64, on: bool) -> Result<(), HistoryError>`

- [ ] **Step 1: Write the failing tests** (adapt existing tests to `Row` via a helper that maps to `(from, text)`)
  - `delete_removes_only_that_row`: push a, b, c; delete b's id; `load` gives c, a; a reopened `History` gives the same.
  - `favorite_survives_the_cap`: push one item, `set_fav(id, true)`, push `HISTORY_CAP` more; `load` has `HISTORY_CAP + 1` rows and the first item with `fav == true`.
  - `favorite_still_expires`: push, `set_fav`, `load(T0 + 7 * DAY + 1)` is empty under 7 days.
  - `old_file_without_fav_opens`: open `History`, push a row, drop the column with a raw `rusqlite::Connection` (`ALTER TABLE received DROP COLUMN fav`), reopen with `History::open`; the row loads with `fav == false`.
  - `debug_hides_text`: `format!("{row:?}")` does not contain the text.

- [ ] **Step 2: Run** `cargo test --lib history` in `src-core`. Expected: compile failure (no `Row`, `delete`, `set_fav`).

- [ ] **Step 3: Implement**
  - Table created with `fav INTEGER NOT NULL DEFAULT 0`; in `open`, when `SELECT fav FROM received LIMIT 0` fails to prepare, run `ALTER TABLE received ADD COLUMN fav INTEGER NOT NULL DEFAULT 0`.
  - Cap SQL: `DELETE FROM received WHERE fav = 0 AND id NOT IN (SELECT id FROM received WHERE fav = 0 ORDER BY id DESC LIMIT ?1)`.

- [ ] **Step 4: Run** `cargo test --lib history`. Expected: all pass.

### Task 2: Inbox remove and favorite

**Files:**

- Modify: `src-core/src/sync.rs`

**Interfaces:**

- Consumes: Task 1 `Row`, `push -> i64`, `delete`, `set_fav`.
- Produces:
  - `Incoming { id: u64, from: String, text: String, fav: bool, #[serde(skip)] row: Option<i64> }`
  - `pub const FAV_CAP: usize = 50;` `pub const NO_ITEM: &str = "item not found";` `pub const FAV_FULL: &str = "favorite limit";` `pub const HISTORY_FAILED: &str = "history unavailable";`
  - `Inbox::remove(&self, id: u64) -> Result<(), &'static str>`
  - `Inbox::favorite(&self, id: u64, on: bool) -> Result<(), &'static str>`

Order: find the item, write disk (when history is on and `row` is `Some`), then change memory. Lock order: `history` then `inner`, as `push` does.

- [ ] **Step 1: Write the failing tests**
  - `remove_drops_one_item_and_its_row`: history on, push a, b; remove a's id; `texts` is `[b]`; a new `Inbox` attached to the same file lists only b.
  - `remove_unknown_id_is_refused`: `Inbox::new(INBOX_CAP).remove(99) == Err(NO_ITEM)`; same for `favorite`.
  - `favorite_is_kept_past_the_cap_and_restored`: `Inbox::new(3)`, history on, push x, favorite x, push 3 more; list has 4 items and x has `fav`; a reattached `Inbox` lists x with `fav == true`.
  - `favorite_in_memory_when_history_off`: no history; favorite then push past cap; x stays.
  - `fifty_first_favorite_is_refused`: `FAV_CAP` favorites in memory, next `favorite(.., true)` is `Err(FAV_FULL)`; `favorite(.., false)` on a marked one is `Ok`.
  - `disk_failure_leaves_memory_unchanged`: history on, push x, drop the table through a second `rusqlite::Connection` on the same file (`DROP TABLE received`); `remove(x) == Err(HISTORY_FAILED)` and x is still listed; same for `favorite`.

- [ ] **Step 2: Run** `cargo test --lib sync::tests`. Expected: compile failure.

- [ ] **Step 3: Implement.** `remember(from, text, row, fav)`: when the non-favorite count reaches `cap`, remove the oldest non-favorite. `attach` passes each `Row`'s id and flag. `push` stores `h.push(..).ok()` as `row`.

- [ ] **Step 4: Run** `cargo test --lib`. Expected: all pass.

### Task 3: Tauri commands

**Files:**

- Modify: `src-core/src/lib.rs`, `src-core/build.rs`, `src-core/capabilities/default.json`, `src-core/src/commands.rs` (capability test list)
- Generated: `src-core/permissions/autogenerated/remove_incoming.toml`, `favorite_incoming.toml` (by the build)

**Interfaces:**

- Consumes: Task 2 `Inbox::remove`, `Inbox::favorite`.
- Produces: commands `remove_incoming(id: u64) -> Result<(), String>`, `favorite_incoming(id: u64, on: bool) -> Result<(), String>`; permissions `allow-remove-incoming`, `allow-favorite-incoming`.

- [ ] **Step 1: Add** `"remove-incoming"` and `"favorite-incoming"` to the capability test list in `commands.rs`.
- [ ] **Step 2: Run** `cargo test --lib capab`. Expected: FAIL naming `remove-incoming`.
- [ ] **Step 3: Implement** both commands (`.map_err(str::to_owned)`), register in `generate_handler!`, `build.rs` and `default.json`.
- [ ] **Step 4: Run** `cargo test --lib`. Expected: all pass.

### Task 4: UI search, star and delete

**Files:**

- Modify: `src-app/Incoming.tsx`, `src-app/i18n.ts`, `src-app/App.test.tsx`

**Interfaces:**

- Consumes: Task 3 commands; `list_incoming` items now carry `fav: boolean`.

Copy (th / en):

- `searchIncoming`: "ค้นหาข้อความเข้า" / "Search received"
- `noMatch`: "ไม่พบข้อความที่ค้นหา" / "No matching text"
- `favoriteFrom(name)`: `รายการโปรดจาก ${name}` / `Favorite from ${name}`
- `deleteFrom(name)`: `ลบข้อความจาก ${name}` / `Delete text from ${name}`
- `itemFailed`: "เปลี่ยนรายการนี้ไม่ได้" / "Could not change this item"
- errors: `"item not found"`: "ไม่พบรายการนี้แล้ว" / "This item is gone"; `"favorite limit"`: "รายการโปรดเต็ม 50 รายการ" / "50 favorites is the limit"
- `keepHistoryHint` th: replace "สูงสุด 50 รายการ" with "สูงสุด 50 รายการ ไม่นับรายการโปรด"; en likewise "not counting favorites".

Search: `fold = (s) => s.normalize("NFKC").toLowerCase()`; query trimmed; empty shows all; matches `text` or `from`. The search field is a `<input type="search">` with `aria-label={m.searchIncoming}`, shown when there are items. Star: `Button` with `aria-pressed={msg.fav}`, label `favoriteFrom`, text "★"/"☆". Delete: `Button` with label `deleteFrom`. After a successful action, refresh via `list_incoming`. Errors: `explain(m, { code, fallback: "itemFailed" })` in a `role="alert"`.

- [ ] **Step 1: Write the failing tests** (in `describe("received history")`)
  - `filters by a Thai query`: items "สวัสดีครับ", "hello"; type "สวัสดี" in the search box; only the first is shown.
  - `matches decomposed sara am`: item text `"ทํางาน"`; query `"ทำ"` shows it.
  - `spaces show everything`: a query of three spaces shows both items.
  - `shows no match`: query "zzz" shows "ไม่พบข้อความที่ค้นหา".
  - `deletes one item`: click "ลบข้อความจาก PC-2"; `invoke` called with `("remove_incoming", { id: 1 })`; the item is gone after refresh.
  - `stars an item`: click "รายการโปรดจาก PC-2" (`aria-pressed="false"`); called with `("favorite_incoming", { id: 1, on: true })`; after refresh the button has `aria-pressed="true"`.
  - `shows a refused favorite`: handler rejects `"favorite limit"`; alert reads "รายการโปรดเต็ม 50 รายการ".
  - `shows a failed delete`: handler rejects `"history unavailable"`; alert reads "เปลี่ยนรายการนี้ไม่ได้".
  - Update fixtures that build items to include `fav: false`.
- [ ] **Step 2: Run** `pnpm test`. Expected: the new tests fail.
- [ ] **Step 3: Implement** as above.
- [ ] **Step 4: Run** `pnpm test` and `pnpm lint`. Expected: pass, coverage ≥ 95%.

### Task 5: Verification record

**Files:**

- Create: `docs/verification/PV-24.md`

- [ ] **Step 1:** Run every AGENTS.md gate; record the real result lines, the Windows manual steps (search Thai, star past 50, delete, restart), limits (in-memory list not pruned by age; history off keeps favorites until close; NFKC folding) and **not verified**: Android, iOS, installed builds.
- [ ] **Step 2:** `pnpm exec biome format --write docs/verification/PV-24.md`, diff, `pnpm lint`.
