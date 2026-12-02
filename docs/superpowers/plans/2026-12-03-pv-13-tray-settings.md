# PV-13 System Tray and Settings Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Keep Pastevia running in the Windows tray after the window closes,
show sync status and errors there, stop the network on quit, and save the
device name, Auto Sync switch and paused devices across restarts.

**Architecture:** Testable logic lives in `settings.rs` (file, name rule,
store), `status.rs` (status text) and `autosync.rs` (failure tracking).
`lib.rs` (excluded from coverage) wires the tray, close-to-hide, shutdown
and commands. The webview gets two new commands only.

**Tech Stack:** Rust (Tauri 2 with `tray-icon` feature, serde_json, tokio),
React/TS (vitest, Testing Library).

**Spec:** `docs/superpowers/specs/2026-12-03-pv-13-tray-settings-design.md`

## Global Constraints

- No new crate or Tauri plugin; only the `tray-icon` feature of `tauri`.
- Settings never hold clipboard text.
- An unreadable or invalid `settings.json` loads as defaults (off, no
  pauses, computer name).
- No tray or menu permission for the webview; capability gains only
  `allow-device-name` and `allow-set-device-name`.
- Error labels from Rust are fixed English strings: `"invalid device name"`,
  `"settings not saved"`.
- Coverage ≥ 95% lines for `src-app` (`pnpm test`) and `src-core`
  (`cargo cov`).
- No commits until phase 7 (`/dev`): record each task as `BASE..working-tree`.

## Review Focus

1. A name of 65+ characters, or only spaces: refused / reset to computer
   name, never saved as-is. Tests in Task 1.
2. `settings.json` hand-edited with a bad paused id or wrong types: loads as
   defaults, Auto Sync off. Tests in Task 1.
3. Many failing devices make the status longer than the Windows tooltip
   (127 characters): status is cut to 127 characters. Test in Task 3.
4. Turning Auto Sync off while the disk is full: the watcher still stops
   (privacy first) and the error is shown. Builder call: off applies in
   memory even when the save fails (deviates from the spec's "save, then
   apply" for off only). Covered by Task 5 manual check; logic is in
   `lib.rs`.
5. A device revoked while paused: dropped from the paused set at next start
   only when trust loaded. Test in Task 1 (`paired_only`).

---

### Task 1: Settings file, name rule, store

**Files:**

- Create: `src-core/src/settings.rs`
- Modify: `src-core/src/lib.rs` (add `pub mod settings;` only)

**Interfaces:**

- Produces:
  - `#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)] #[serde(deny_unknown_fields)] pub struct Settings { pub name: Option<String>, pub auto_sync: bool, pub paused: Vec<String> }`
  - `pub fn load(path: &Path) -> Settings`
  - `pub fn name_input(raw: &str) -> Result<Option<String>, String>`
  - `pub fn paired_only(paused: Vec<String>, peers: &Peers) -> Vec<String>`
  - `pub struct SettingsStore` with `pub fn new(path: Option<PathBuf>, s: Settings) -> Self`,
    `pub fn get(&self) -> Settings`,
    `pub fn update(&self, f: impl FnOnce(&mut Settings)) -> Result<(), String>`
  - `pub const NOT_SAVED: &str = "settings not saved";`
    `pub const BAD_NAME: &str = "invalid device name";`

- [ ] **Step 1: Write the failing tests** in `settings.rs` `mod tests`
      (temp dir per test, as `autosync.rs` `peers_with` does):
  - `missing_file_is_default`: `load(dir/"settings.json") == Settings::default()`.
  - `round_trip`: `update(|s| { s.name = Some("PC-1".into()); s.auto_sync = true; s.paused = vec![ID] })`, then `load(path)` equals `get()`.
  - `invalid_json_is_default`: file `b"{"` → default.
  - `unknown_field_is_default`: `{"name":null,"auto_sync":true,"paused":[],"x":1}` → default.
  - `bad_paused_id_is_default`: `{"name":null,"auto_sync":true,"paused":["xyz"]}` → default (`auto_sync` false).
  - `bad_name_is_default`: name of `"ก".repeat(65)` in file → default.
  - `name_input_rules`: `"  "` → `Ok(None)`; `" PC-1 "` → `Ok(Some("PC-1"))`; `"ก".repeat(64)` → `Ok(Some(..))`; `"ก".repeat(65)` → `Err("invalid device name")`.
  - `failed_save_changes_nothing`: store whose path is a directory that does not exist (`dir/"no"/"settings.json"`); `update(|s| s.auto_sync = true)` → `Err("settings not saved")` and `get().auto_sync == false`.
  - `no_path_cannot_save`: `SettingsStore::new(None, ..).update(..)` → `Err("settings not saved")`.
  - `paired_only_drops_unpaired`: peers holding identity A; `paired_only(vec![a_id, "b".repeat(32)], &peers) == vec![a_id]`.

- [ ] **Step 2: Run, expect compile failure**

Run: `cd src-core; cargo test --lib settings`
Expected: FAIL, `settings` items not found.

- [ ] **Step 3: Implement** `settings.rs`. `load` validates name with
      `crate::transport::peers::valid_name` (make it `pub(crate)` reachable if
      not) and ids with `crate::discovery::is_device_id`; any failure returns
      default. `update` clones, applies `f`, writes `settings.json.tmp` then
      renames (as `Peers::change`), and only then replaces the live value.
      Module doc: settings never hold clipboard text.

- [ ] **Step 4: Run, expect pass**

Run: `cd src-core; cargo test --lib settings`
Expected: all `settings::tests` pass.

### Task 2: Auto-sync failure and start-failed tracking

**Files:**

- Modify: `src-core/src/autosync.rs`

**Interfaces:**

- Consumes: nothing new.
- Produces on `AutoSync`:
  - `pub fn record_send(&self, id: &str, ok: bool)`
  - `pub fn failed(&self) -> Vec<String>` (sorted device ids)
  - `pub fn set_start_failed(&self, failed: bool)`
  - `pub fn start_failed(&self) -> bool`
  - `set_on(false)` also clears the failed set.

- [ ] **Step 1: Write the failing tests** in `autosync.rs` `mod tests`:
  - `failed_send_is_listed_until_success`: `record_send(B, false)` → `failed() == [B]`; `record_send(B, true)` → empty.
  - `failures_are_per_device`: fail A and B, succeed B → `failed() == [A]`.
  - `turning_off_clears_failures`: fail B, `set_on(false)` → empty.
  - `start_failed_flag`: default false; `set_start_failed(true)` → true.

- [ ] **Step 2: Run, expect compile failure**

Run: `cd src-core; cargo test --lib autosync`
Expected: FAIL, methods not found.

- [ ] **Step 3: Implement** with `failed: BTreeSet<String>` and
      `start_failed: bool` in `State`. Update the module doc: the switch and
      paused set are now restored from settings by the app.

- [ ] **Step 4: Run, expect pass**

Run: `cd src-core; cargo test --lib autosync`
Expected: all pass.

### Task 3: Status text

**Files:**

- Create: `src-core/src/status.rs`
- Modify: `src-core/src/lib.rs` (`pub mod status;` only)

**Interfaces:**

- Produces:
  - `pub struct StatusInput { pub receiver_ok: bool, pub auto_on: bool, pub start_failed: bool, pub online: usize, pub paired: usize, pub paused: usize, pub failed_names: Vec<String> }`
  - `pub fn status_text(s: &StatusInput) -> String`
  - `pub const TOOLTIP_MAX: usize = 127;`

Parts, joined by `" · "`, in this order, each only when it applies:
`"Auto Sync เปิด"` / `"Auto Sync ปิด"` (always);
`"ออนไลน์ {online}/{paired}"` (always);
`"หยุดชั่วคราว {paused}"` (paused > 0);
`"รับข้อความไม่ได้"` (!receiver_ok);
`"เปิด Auto Sync ไม่ได้"` (start_failed);
`"ส่งไม่สำเร็จ: {names joined by ", "}"` (failed_names not empty).
Result cut to `TOOLTIP_MAX` characters (chars, not bytes).

- [ ] **Step 1: Write the failing tests** in `status.rs`:
  - `normal_line`: on, online 1, paired 2, paused 1 → `"Auto Sync เปิด · ออนไลน์ 1/2 · หยุดชั่วคราว 1"`.
  - `off_without_pauses`: off, 0/0 → `"Auto Sync ปิด · ออนไลน์ 0/0"`.
  - `errors_are_appended`: on, 0/1, receiver down, start failed, failed `["PC-2"]` → `"Auto Sync เปิด · ออนไลน์ 0/1 · รับข้อความไม่ได้ · เปิด Auto Sync ไม่ได้ · ส่งไม่สำเร็จ: PC-2"`.
  - `long_status_is_cut`: 20 failed names of `"ก".repeat(64)` → `chars().count() == 127`.

- [ ] **Step 2: Run, expect compile failure**

Run: `cd src-core; cargo test --lib status`
Expected: FAIL.

- [ ] **Step 3: Implement** `status_text`.

- [ ] **Step 4: Run, expect pass**

Run: `cd src-core; cargo test --lib status`
Expected: all pass.

### Task 4: Stopping `serve` closes the port

**Files:**

- Modify: `src-core/src/sync.rs` (test only)

**Interfaces:**

- Consumes: `sync::serve`, `Listener::bind`, `Listener::local_addr`.
- Produces: proof that aborting the spawned `serve` task drops the listener.

- [ ] **Step 1: Write the test** `aborted_serve_refuses_connections`
      (`#[tokio::test]`): bind a pinned listener on `127.0.0.1:0` as
      `receiver_with` does, `let h = tokio::spawn(serve(..))`, check
      `tokio::net::TcpStream::connect(addr).await.is_ok()`, then `h.abort();
  let _ = h.await;` and assert `TcpStream::connect(addr).await.is_err()`.

- [ ] **Step 2: Run, expect pass** (it pins existing behaviour that Task 5
      relies on; break check: comment out `h.abort()` and see it fail, then
      restore).

Run: `cd src-core; cargo test --lib aborted_serve_refuses_connections`
Expected: 1 passed.

### Task 5: Wire tray, settings, close-to-hide and quit in `lib.rs`

**Files:**

- Modify: `src-core/Cargo.toml` (`tauri = { version = "2", features = ["tray-icon"] }`)
- Modify: `src-core/src/lib.rs`
- Modify: `src-core/build.rs` (add `"device_name"`, `"set_device_name"`)
- Modify: `src-core/capabilities/default.json` (add `"allow-device-name"`, `"allow-set-device-name"`)
- Modify: `src-core/src/commands.rs` test `capability_grants_only_app_commands` (add `set-auto-sync`, `set-paused`, `auto-sync-state`, `device-name`, `set-device-name`)

**Interfaces:**

- Consumes: Task 1 `SettingsStore`, `load`, `name_input`, `paired_only`,
  `NOT_SAVED`; Task 2 `record_send`, `failed`, `set_start_failed`,
  `start_failed`; Task 3 `StatusInput`, `status_text`.
- Produces (IPC): `device_name() -> String`,
  `set_device_name(name: String) -> Result<(), String>`.

- [ ] **Step 1: Extend the capability test** with the five names; run
      `cd src-core; cargo test --lib capability_grants_only_app_commands`;
      expected FAIL on `device-name`.

- [ ] **Step 2: Settings at start.** In `setup`: `settings::load(data/"settings.json")`;
      when trust is `Ok`, `paired_only` the paused list; apply each paused id
      with `AutoSync::set_paused`; manage `SettingsStore`. `DeviceName` becomes
      `struct DeviceName(Mutex<String>)`, initial value saved name or
      `display_name(COMPUTERNAME)`; pairing commands read a clone.

- [ ] **Step 3: One Auto Sync switch.** Move the body of `set_auto_sync`
      (Windows) into `fn switch_auto_sync(app: &AppHandle, on: bool) -> Result<(), String>`,
      used by the command and the tray. On: identity check, start watcher if
      none (failure → `set_start_failed(true)`, `Err(AUTO_SYNC_UNAVAILABLE)`),
      `store.update(auto_sync = true)` (failure → stop the watcher it started,
      return `NOT_SAVED`), `set_on(true)`, `set_start_failed(false)`. Off: stop
      watcher, `set_on(false)`, `set_start_failed(false)`, then
      `store.update(auto_sync = false)` and return its result (Review Focus 4).
      After setup state is managed, if `settings.auto_sync`, call
      `switch_auto_sync(app, true)` and ignore the result (status shows it).
      Non-Windows `set_auto_sync` stays as is.

- [ ] **Step 4: Pause and name commands.** `set_paused`: validate, then
      `store.update` the paused list (insert/remove, keep sorted, no
      duplicates), then `autosync.set_paused`. `device_name` returns the
      current name. `set_device_name`: `name_input`, `store.update(name)`, then
      set `DeviceName` to the saved name or the computer name.

- [ ] **Step 5: Record send results.** In `send_auto`, the closure sends,
      then `autosync.record_send(&fp.device_id(), result.is_ok())`.

- [ ] **Step 6: Tray.** In `setup`, build a menu: disabled `MenuItem`
      (status), `CheckMenuItem` "Auto Sync", `MenuItem` "เปิดหน้าต่าง",
      `MenuItem` "ออก". `TrayIconBuilder::new()` with
      `app.default_window_icon()`, the menu, `show_menu_on_left_click(false)`,
      left click (`TrayIconEvent::Click` with `MouseButton::Left`,
      `MouseButtonState::Up`) shows and focuses `main`. Menu events: Auto Sync
      → `switch_auto_sync(!is_on)`; show → show and focus `main`; quit →
      `shutdown`. Spawn a task that every `POLL` (2 s) builds `StatusInput`
      (receiver `Ok`, `is_on`, `start_failed`, online = paired ids that
      `mdns_addr` finds, paired count, paused count, failed ids mapped to
      paired names) and sets the status item text, tray tooltip and check
      state.

- [ ] **Step 7: Close and quit.** `.on_window_event`: `CloseRequested` →
      `api.prevent_close()` and `window.hide()`. Keep the `serve` task handle in
      managed `struct Server(Mutex<Option<tauri::async_runtime::JoinHandle<()>>>)`.
      `fn shutdown(app: &AppHandle)`: take and stop the watcher,
      `autosync.set_on(false)` (memory only), take the server handle,
      `abort()` it and `block_on` it, `PairingSession::cancel` (ignore
      error), `Discovery::stop()`, then `app.exit(0)`. `RunEvent::Exit` calls
      the same steps except `exit` (idempotent: every step takes an `Option`).

- [ ] **Step 8: Run the Rust gates**

Run: `cd src-core; cargo fmt --check; cargo clippy --all-targets -- -D warnings; cargo test --lib`
Expected: clean, all lib tests pass (last line `test result: ok.`).

### Task 6: Device name field and tray sync in the window

**Files:**

- Modify: `src-app/App.tsx`
- Test: `src-app/App.test.tsx`

**Interfaces:**

- Consumes (IPC): `device_name`, `set_device_name { name }`,
  `auto_sync_state`.

- [ ] **Step 1: Write the failing tests** (add `device_name: () => "PC-1"`
      to the default handlers):
  - `shows the saved device name`: textbox labelled `"ชื่ออุปกรณ์"` has value `"PC-1"`.
  - `saves the device name`: type `"Laptop"`, click button `"บันทึกชื่อ"` → `invoke` called with `"set_device_name", { name: "Laptop" }`; status `"บันทึกชื่อแล้ว"`; field shows the value `device_name` returns afterwards.
  - `maps a bad name error`: `set_device_name` rejects `"invalid device name"` → alert `"ชื่ออุปกรณ์ต้องยาว 1–64 ตัวอักษร"`.
  - `maps a save error`: rejects `"settings not saved"` → alert `"บันทึกการตั้งค่าไม่ได้"`.
  - `follows tray changes`: `auto_sync_state` returns off at first, then on; after advancing the 2 s poll (fake timers, as the device-poll tests do) the Auto Sync box is checked.
  - Update `starts off` only if needed; it still holds with the default handler.

- [ ] **Step 2: Run, expect failure**

Run: `pnpm test`
Expected: the new tests FAIL.

- [ ] **Step 3: Implement**: a labelled input `id="device-name"` with
      label `"ชื่ออุปกรณ์"` and a `"บันทึกชื่อ"` button, loaded from
      `device_name` on mount and reloaded after save; two `ERROR_TEXT`
      entries; the poll `refresh` also reads `auto_sync_state` and sets
      `autoOn` and `paused`; replace the "Memory-only … off after every app
      start" comment.

- [ ] **Step 4: Run, expect pass**

Run: `pnpm lint; pnpm test`
Expected: lint clean; all tests pass, coverage ≥ 95%.

### Task 7: Manual check and verification record

**Files:**

- Create: `docs/verification/PV-13.md`

- [ ] **Step 1: Full gates**: `pnpm lint`, `pnpm test`, `pnpm build`,
      `cd src-core; cargo fmt --check; cargo clippy --all-targets -- -D warnings; cargo test --lib; cargo cov`.
      Record the real last lines.
- [ ] **Step 2: Manual run** `pnpm tauri dev` on this Windows PC:
      close window → tray icon stays, left click reopens; tray Auto Sync toggles
      and the window box follows within 2 s; quit → `netstat -ano | findstr 47321`
      shows no listener; restart → name, Auto Sync and pauses restored.
      Record each result as done or not done; nothing is claimed untried.
- [ ] **Step 3: Write `docs/verification/PV-13.md`** (format as `PV-12.md`):
      criteria → evidence, gate results, known limits from the spec, then
      `pnpm exec biome format --write` it and check the diff is whitespace only.
