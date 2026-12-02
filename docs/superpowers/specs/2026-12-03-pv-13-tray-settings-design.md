# PV-13 — System tray and settings (design)

Date: 2026-12-03. Size: a project. Requirement: FR-07 (system tray and
connection status: show connection, errors and pause). Depends on PV-12.

## Intent

Pastevia keeps running in the Windows notification area after its window is
closed, shows at a glance whether sync works, and remembers the user's
choices across restarts. Notion PV-13 objective: tray status, pause, quit,
device name, revoke. Acceptance criteria:

1. Closing the window leaves the tray usable.
2. Quit stops the network.
3. Real test results and limits are recorded.

Today closing the window exits the app, there is no tray, auto-sync send
failures are silent (PV-12 limit), the device name is fixed to
`COMPUTERNAME`, and the Auto Sync switch and paused set live in memory only
("Settings storage is PV-13", PV-12 spec).

## Goals

- A tray icon, built in Rust, with this menu:
  - a status line (disabled item, also the icon tooltip);
  - "Auto Sync" check item, the same switch as the window's;
  - "เปิดหน้าต่าง" (show window); a left click on the icon does the same;
  - "ออก" (quit).
- Closing the window hides it; the app, the listener, discovery and auto
  sync keep running.
- Quit stops the network before the process exits: the clipboard watcher,
  the incoming-text listener, any pairing session, and discovery (mDNS
  goodbye, as today on exit).
- Status text (Thai), computed by one pure function from:
  - receiver running or not;
  - Auto Sync on or off;
  - number of paired devices that mDNS lists now (online) and paired total;
  - number of paused devices;
  - the paired devices whose most recent auto-sync send failed;
  - whether Auto Sync failed to start (at restore or from the switch).
    Errors are appended to the normal line, never replace it. Example:
    `Auto Sync เปิด · ออนไลน์ 1/2 · หยุดชั่วคราว 1 · ส่งไม่สำเร็จ: PC-2`.
    Refreshed every 2 s by a Rust task.
- Settings saved in `settings.json` in the app data directory (next to
  `peers.json`): device name, Auto Sync on/off, paused device ids. Restored
  at start: if Auto Sync was on, the watcher starts as if the user had
  switched it on; if that fails, it stays off and the status says so.
  (Builder call) The file keeps `auto_sync: true`, so the next start tries
  again: the user's opt-in stands, only this run failed. The start-failed
  flag clears on the next successful switch-on or on switch-off.
- Device name editable in the main window (a text field and a save button).
  It is the name other devices see during pairing.
- Revoke stays where it is (main window, `PairedList`).
- The window's Auto Sync switch and paused set follow changes made from the
  tray (the window re-reads `auto_sync_state` on its existing 2 s poll).

## Non-goals

- Start with Windows (autostart), single-instance guard, notifications.
- Per-device pause or revoke from the tray menu (they stay in the window).
- Editing the name from the tray (a menu cannot take text input).
- Renaming on devices already paired: they keep the name stored at pairing.
- Retry of failed auto-sync sends.
- Tray on macOS or Linux; not tested there.

## Anti-goals

- Settings never hold clipboard text. `AutoSync::last` is not saved.
- A settings file that cannot be read never turns Auto Sync on: an invalid
  file loads as defaults (off, no pauses, computer name).
- No new Tauri plugin or crate for storage: `serde_json`, as `Peers` does.
- No new webview permission for tray or menu: the tray is Rust-only.

## Constraints

- AGENTS.md: React/TS + Rust, native APIs behind traits where they exist,
  minimal IPC allowlist, external input validated, no clipboard logging,
  95% line coverage for `src-app` and `src-core`, tests mocked for system
  and network.
- `tauri` gains the `tray-icon` feature (same crate, no new dependency).
- The tray menu itself cannot be driven by unit tests; it is checked by hand
  in `pnpm tauri dev` and recorded as such.

## Approaches

1. **Rust tray (picked by the user).** Tray and menu built in `lib.rs`
   setup; logic (status text, settings load/save, shutdown) in testable
   functions. Works while the webview is hidden, no new IPC for the tray.
2. JS tray via `@tauri-apps/api/tray`: less Rust, tested with vitest, but it
   needs tray/menu permissions for the webview (against the minimal-IPC
   rule) and relies on JS running in a hidden window.
3. Approach 1 with `tauri-plugin-store`: adds a dependency for what
   `serde_json` does in a few lines.

## Design

### Settings (`src-core/src/settings.rs`)

```rust
#[derive(Serialize, Deserialize, Default, PartialEq, Debug)]
pub struct Settings {
    pub name: Option<String>,   // None = computer name
    pub auto_sync: bool,
    pub paused: Vec<String>,    // device ids
}
```

- `load(path)`: missing file or invalid JSON or an invalid field gives
  `Settings::default()`. Invalid field: a name that fails the name rule,
  or a paused id that fails `is_device_id`.
- `save(path, &settings)`: write `settings.json.tmp`, then rename, like
  `Peers::change`. A failed save returns `"settings not saved"` and the
  change is not applied. One `Mutex<Settings>` guards saves from the tray
  and the window.
- (Builder call) Switching Auto Sync on: start the watcher, then save, then
  `set_on`; a failed save stops the watcher again. Off, pause and rename:
  save, then apply.
- (Builder call) Paused ids of devices no longer paired are dropped in
  memory at start, only when trust loaded; the file is rewritten at the next
  save. Without trust nothing is dropped. Revoke does not touch settings.
- Name rule: trimmed, 1–64 characters (same as `valid_name`). (Builder
  call) An empty field resets to `None`, the computer name, so no separate
  reset command is needed. The display name falls back to
  `commands::display_name(COMPUTERNAME)` when `name` is `None`.
  `set_device_name` works without trust; it only affects pairing.

### Commands (IPC)

- New: `device_name() -> String`, `set_device_name(name) -> Result<(), String>`.
  Both added to `build.rs` and `capabilities/default.json`.
- Changed: `set_auto_sync` and `set_paused` save settings before applying.
- `DeviceName` becomes a `Mutex<String>` so pairing reads the current name.

### Auto-sync error

- (Builder call) `send_auto` records the result per device: a failure adds
  the device id to a failed set, a success to that device removes it.
  Turning Auto Sync off clears the set. The status shows the paired names
  of the failed devices.
- Errors show in the tray only; `auto_sync_state` keeps its shape.
- Only fixed labels and the paired device name are stored, never text.

### Tray

- Built in `setup` with `TrayIconBuilder`, the app icon, the menu above.
- Menu events: Auto Sync item calls the same function as the
  `set_auto_sync` command; show item shows and focuses the `main` window;
  quit item runs shutdown.
- A Rust task updates the status item text and tooltip, and the check
  state of the Auto Sync item, every 2 s.

### Close and quit

- `on_window_event`: `CloseRequested` → `prevent_close` and hide.
- Shutdown (quit item, and `RunEvent::Exit` as a backstop):
  stop the watcher, set auto sync off in memory (not in settings), abort
  the `serve` task (drops the listener so the port closes), cancel any
  pairing session, `Discovery::stop`, then `app.exit(0)`.
- Testable part: a `Network` holder for the serve task handle with
  `stop()`; a test binds a listener on an ephemeral port, starts `serve`,
  calls `stop()`, and asserts a new connection is refused.

### UI (`src-app`)

- Device name field + save in the main window; errors mapped in
  `ERROR_TEXT` (`"invalid device name"`, `"settings not saved"`).
- The 2 s poll also reads `auto_sync_state`, so tray changes show.
- Startup comment "off after every app start" is replaced: state comes from
  saved settings.

## Left to the builder

- Exact Thai wording of status lines and menu items.
- Module and function names beyond those above.
- Whether the status task and the UI poll share the 2 s constant.

## Known limits (to record in verification)

- Links already accepted before quit are not individually closed; the
  process exit ends them right after the listener is dropped.
- The tray is checked by hand on one Windows machine only.
- (Builder call) Windows log-off or shutdown may end the process before
  `RunEvent::Exit`; only the quit menu item is promised to stop the network
  first.
- A renamed device shows its old name on devices that paired before.
