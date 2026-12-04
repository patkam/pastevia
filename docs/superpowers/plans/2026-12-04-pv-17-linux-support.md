# PV-17 Linux X11 & Wayland Support Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Pastevia builds, tests and bundles on Linux, with Secret Service identity storage, an event-driven clipboard watcher for X11 (XFixes) and Wayland (data-control), capability detection that reports "not supported" instead of claiming auto sync, and Linux language/device name, evidenced by a GitHub Actions `ubuntu-24.04` run under three sessions and a WSL2/WSLg run.

**Architecture:** Pure logic (session detection, secret hint, POSIX locale tags, start-error message) lives in shared files and is tested on Windows. Thin Linux-only native files (`keystore/secret_service.rs`, `watcher/linux.rs`) are excluded from `cargo cov` like their Windows and macOS counterparts and are proven by `#[ignore]` tests run on the Linux runner.

**Tech Stack:** Rust 2024, Tauri 2, `arboard` 3.7 (`wayland-data-control`), `x11rb` 0.13 (`xfixes`), `wayland-client` + data-control protocol crates (versions `arboard` locks), `secret-service` (blocking, `zbus` 5), GitHub Actions `ubuntu-24.04`, WSL2 Ubuntu 24.04 with WSLg.

**Spec:** `docs/superpowers/specs/2026-12-04-pv-17-linux-support-design.md`

## Global Constraints

- No code comments in code or config (AGENTS.md); `biome-ignore` and similar tool directives only.
- Coverage ≥ 95 % lines on `src-app` (`pnpm test`) and `src-core` (`cargo cov`).
- Nothing about Linux is claimed from Windows. WSL results are labelled "WSL2/WSLg on Windows", never "desktop Linux". A gate not run is **not verified**.
- No clipboard content or secret in any log, CI output or file.
- Secret Service attributes: `service=pastevia`, `account=device-identity`. No file-based fallback.
- Secret hint MIME type: `x-kde-passwordManagerHint`. Existing debounce `QUIET` 150 ms unchanged.
- Backend error strings: `"auto sync not supported"` (new), `"auto sync unavailable"` (unchanged).
- UI copy: Thai `"เดสก์ท็อปนี้ไม่รองรับ Auto Sync — ส่ง/รับเองได้ตามปกติ"`; English `"This desktop doesn't support Auto Sync — manual send and receive still work"`.
- New dependencies only under `[target.'cfg(target_os = "linux")'.dependencies]` (and the matching dev-dependencies section).
- Commits and pushes only to branch `pv-17-linux`, never `main`; at most 6 Linux CI runs; a gate that cannot run on the runner stops the loop and is reported not verified. One macOS `workflow_dispatch` run at the end, counted apart.
- WSL: the owner runs anything needing `sudo` or a keyring password; `.wslconfig` and the Windows firewall are not changed.

## Review Focus

1. Wayland session that also has `DISPLAY` (XWayland present) but no data-control: must be not supported, never fall through to X11. Test: `detect_rules` case `wayland_without_data_control_ignores_display` (Task 1).
2. Plain X11 detected on an XWayland server (WSLg X11 mode, `env -u WAYLAND_DISPLAY` on GNOME): not supported. Test: `detect_rules` case `xwayland_is_not_supported` (Task 1).
3. Password-manager copy offering text plus `x-kde-passwordManagerHint`: skipped before the text is read. Tests: `secret_hint_rules` (Task 1), `skips_secret_hint` on Wayland (Task 3).
4. Received text written while no clipboard manager runs: still pasteable by another process after the write call returns. Test: `received_text_outlives_writer` on X11 and Wayland (Task 3).
5. Locale values `th_TH.UTF-8`, `th_TH@latin`, `C`, `POSIX`, empty, `en_US.UTF-8`: only Thai forms map to Thai. Test: `from_tag_accepts_posix_locales` (Task 1).

---

### Task 1: Shared pure logic

**Files:**

- Modify: `src-core/src/i18n.rs` (extend `from_tag`, add `from_env`, tests)
- Modify: `src-core/src/watcher.rs` (add `Session`, `detect`, `has_secret_hint`, `NOT_SUPPORTED`, `start_error`, tests)
- Modify: `src-app/i18n.ts`, `src-app/App.test.tsx` (new message)

**Interfaces:**

- Produces:
  - `impl Lang { pub fn from_tag(tag: &str) -> Lang }` — also accepts `th_*` and `th.*`/`th@*`
  - `impl Lang { pub fn from_env(get: impl Fn(&str) -> Option<String>) -> Lang }` — first non-empty of `LC_ALL`, `LC_MESSAGES`, `LANG`, else `En`
  - `pub struct Probe { pub wayland_display: bool, pub display: bool, pub data_control: bool, pub xfixes: bool, pub xwayland: bool }`
  - `pub enum Session { X11, Wayland, NotSupported }`
  - `pub fn detect(p: &Probe) -> Session`
  - `pub const SECRET_HINT: &str = "x-kde-passwordManagerHint"`
  - `pub fn has_secret_hint<'a>(types: impl IntoIterator<Item = &'a str>) -> bool`
  - `pub const NOT_SUPPORTED: ClipboardError = ClipboardError::Unavailable("desktop not supported")`
  - `pub fn start_error(e: &ClipboardError) -> &'static str` — `NOT_SUPPORTED` → `"auto sync not supported"`, anything else → `"auto sync unavailable"`

- [ ] **Step 1: Write the failing tests**

```text
i18n::tests::from_tag_accepts_posix_locales
  from_tag("th_TH.UTF-8") == Th; from_tag("th_TH") == Th; from_tag("th_TH@latin") == Th; from_tag("th.UTF-8") == Th
  from_tag("C") == En; from_tag("POSIX") == En; from_tag("en_US.UTF-8") == En; from_tag("thx") == En
  existing from_tag_rules unchanged
i18n::tests::from_env_order
  {LC_ALL: "th_TH.UTF-8", LANG: "en_US.UTF-8"} → Th
  {LC_ALL: "", LC_MESSAGES: "en_US", LANG: "th_TH"} → En
  {LANG: "th_TH.UTF-8"} → Th
  {} → En
watcher::tests::detect_rules
  wayland+data_control → Wayland
  wayland_without_data_control_ignores_display: wayland, display, xfixes, no data_control → NotSupported
  display+xfixes, not xwayland → X11
  xwayland_is_not_supported: display+xfixes+xwayland → NotSupported
  display without xfixes → NotSupported
  nothing → NotSupported
watcher::tests::secret_hint_rules
  ["text/plain;charset=utf-8"] → false; [] → false
  ["text/plain;charset=utf-8", "x-kde-passwordManagerHint"] → true
watcher::tests::start_error_messages
  start_error(&NOT_SUPPORTED) == "auto sync not supported"
  start_error(&ClipboardError::Unavailable("watcher start failed")) == "auto sync unavailable"
  start_error(&ClipboardError::Unavailable("not supported")) == "auto sync unavailable"
App.test.tsx: "shows not-supported message when auto sync is not supported"
  handlers.set_auto_sync = reject("auto sync not supported"); toggling shows the Thai and English copy from Global Constraints
```

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test --manifest-path src-core/Cargo.toml i18n::tests watcher::tests` — Expected: compile errors for `from_env`, `detect`, `has_secret_hint`, `start_error`.
Run: `pnpm test` — Expected: the new App test fails.

- [ ] **Step 3: Implement the signatures above** in the named files; add the backend string to both language maps in `src-app/i18n.ts` with the exact copy.

- [ ] **Step 4: Run and see them pass**

Run: `cargo test --manifest-path src-core/Cargo.toml` — Expected: `test result: ok.`
Run: `pnpm test` — Expected: all pass, coverage ≥ 95 %.

- [ ] **Step 5: Close the task**

Run: `.claude/skills/dev/scripts/task-done-checked docs/superpowers/plans/2026-12-04-pv-17-linux-support.md 1 <BASE> -- cargo test --manifest-path src-core/Cargo.toml`

### Task 2: Linux key store, language, device name

**Files:**

- Create: `src-core/src/keystore/secret_service.rs`
- Modify: `src-core/src/keystore.rs` (`#[cfg(target_os = "linux")] pub mod secret_service;`)
- Modify: `src-core/src/lib.rs` (`load_trust`, `computer_name` Linux branches)
- Modify: `src-core/src/i18n.rs` (`Lang::system` Linux branch calls `from_env(|k| std::env::var(k).ok())`)
- Modify: `src-core/Cargo.toml`, `src-core/Cargo.lock`, `src-core/.cargo/config.toml` (cov ignore `keystore.secret_service\.rs$`)

**Interfaces:**

- Consumes: `SecretStore`, `StoreError` (`keystore.rs`); `Lang::from_env` (Task 1)
- Produces:
  - `pub const IDENTITY_SERVICE: &str = "pastevia"; pub const IDENTITY_ACCOUNT: &str = "device-identity";`
  - `pub struct SecretServiceStore` with `pub fn new(service: &'static str, account: &'static str) -> Self`, `impl SecretStore`
  - Linux `computer_name()` = `display_name(std::fs::read_to_string("/proc/sys/kernel/hostname").ok())`

- [ ] **Step 1: Write the ignored real-system test**

```text
keystore::secret_service::tests::secret_service_round_trip   #[ignore]
  uses service "pastevia-test", account "round-trip"
  load() == Ok(None) on a clean store
  load_or_create twice → same fingerprint
  deletes the item at the end
```

- [ ] **Step 2: Implement `SecretServiceStore`** with `secret-service` blocking API (`features = ["rt-tokio-crypto-rust"]`), default collection, unlock if locked, search by both attributes; no item → `Ok(None)`; any error → `Err(StoreError::Io)`. Wire `load_trust` and `computer_name` for `cfg(target_os = "linux")`; other non-Windows/macOS targets keep `"key store unavailable"`.

- [ ] **Step 3: Windows gates still pass**

Run: `cargo clippy --manifest-path src-core/Cargo.toml --all-targets -- -D warnings` — Expected: no warnings.
Run: `cargo cov` in `src-core` — Expected: ≥ 95 %. Linux compile is proven in Task 4.

- [ ] **Step 4: Close the task** with `task-done-checked … 2 <BASE> -- cargo test --manifest-path src-core/Cargo.toml`

### Task 3: Linux watcher, clipboard owner and wiring

**Files:**

- Create: `src-core/src/watcher/linux.rs`
- Modify: `src-core/src/watcher.rs` (`mod linux`, `pub use linux::LinuxWatcher as PlatformWatcher` under `cfg(target_os = "linux")`)
- Modify: `src-core/src/clipboard/system.rs` (Linux ignored tests)
- Modify: `src-core/src/lib.rs` (`cfg(any(windows, target_os = "macos"))` → add `target_os = "linux"` for `Watcher`, `switch_auto_sync`, `shutdown`; map start errors with `watcher::start_error`; Linux-only `ClipboardOwner(Mutex<Option<SystemClipboard>>)` managed at setup)
- Modify: `src-core/Cargo.toml`, `Cargo.lock`, `.cargo/config.toml` (cov ignore `watcher.linux\.rs$`)

**Interfaces:**

- Consumes: `detect`, `Probe`, `Session`, `has_secret_hint`, `NOT_SUPPORTED`, `start_error` (Task 1); `debounce`, `QUIET`
- Produces: `LinuxWatcher::start(on_change: impl FnMut(String) + Send + 'static) -> Result<Self, ClipboardError>`, `stop(self)`, stop on drop

- [ ] **Step 1: Write the ignored real-system tests**

```text
watcher::linux::tests::reports_a_copy            #[ignore]  write "pv17-copy ไทย" via SystemClipboard → on_change gets it within 2 s
watcher::linux::tests::skips_secret_hint         #[ignore]  Wayland only (returns early on X11): offer text/plain + x-kde-passwordManagerHint via wl-clipboard-rs copy_multi (dev-dependency) → nothing reported within 1 s
watcher::linux::tests::start_says_not_supported  #[ignore]  LinuxWatcher::start(..) == Err(NOT_SUPPORTED); run only under weston
clipboard::system::tests::received_text_outlives_writer  #[ignore]  keep one SystemClipboard alive, write "pv17-owner" through a second instance and drop it, read back with `xclip -o -selection clipboard` or `wl-paste -n` (by session) == "pv17-owner"
```

- [ ] **Step 2: Implement `LinuxWatcher`**: build a `Probe` (Wayland registry globals; X11 `QueryExtension` for `XFIXES` and `XWAYLAND`), `detect`; `NotSupported` → `Err(NOT_SUPPORTED)`; X11 → `XFixesSelectSelectionInput(CLIPBOARD, SET_SELECTION_OWNER)` on a hidden window; Wayland → data-control device on the first seat, signal on `selection` with an offer; read step skips when `has_secret_hint` over offered types (Wayland) or `TARGETS` (X11), then reads via `SystemClipboard`. Enable `arboard` `wayland-data-control` and `x11rb` `xfixes` on Linux. Count `ext_data_control_manager_v1` only if the locked `wl-clipboard-rs` reads through it.

- [ ] **Step 3: Wire `lib.rs`** as listed under Files; `switch_auto_sync` returns `watcher::start_error(&e).to_owned()` on start failure.

- [ ] **Step 4: Windows gates still pass**

Run: `cargo test --manifest-path src-core/Cargo.toml` — Expected: `test result: ok.`
Run: `cargo clippy --manifest-path src-core/Cargo.toml --all-targets -- -D warnings` — Expected: no warnings.

- [ ] **Step 5: Close the task** with `task-done-checked … 3 <BASE> -- cargo test --manifest-path src-core/Cargo.toml`

### Task 4: Linux CI and the runs

**Files:**

- Create: `.github/workflows/linux.yml`
- Modify: `.github/workflows/macos.yml` (`push.branches-ignore: [pv-17-linux]`)
- Modify: `src-core/tauri.conf.json` only if the `.deb`/`.AppImage` build demands it

- [ ] **Step 1: Write `linux.yml`** per the spec's CI section: `ubuntu-24.04`, same path filters and gate steps as `macos.yml`; apt `libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev xvfb sway weston gnome-keyring dbus-x11 xclip wl-clipboard`; ignored tests as three steps:
  1. `xvfb-run -a dbus-run-session -- sh -c '<unlock keyring> && cargo test -- --ignored --test-threads=1 --skip start_says_not_supported'`
  2. headless `sway` (`WLR_BACKENDS=headless`), same command with `WAYLAND_DISPLAY` set
  3. headless `weston`, `cargo test -- --ignored --exact watcher::linux::tests::start_says_not_supported`
  - then `pnpm tauri build --bundles deb,appimage`, upload both.
- [ ] **Step 2: Commit and push** to `pv-17-linux` (owner-approved). Read the run with `gh run watch` in the background; record each run in `docs/verification/PV-17.md`. Fix and re-push until green or 6 runs used.
- [ ] **Step 3: macOS regression run**: `gh workflow run macos.yml --ref pv-17-linux` once, after Linux is green. Record the result; a runner-acquisition failure is recorded as not verified.

### Task 5: WSL2/WSLg run

- [ ] **Step 1: Give the owner the `sudo` commands** (apt packages from Task 4 plus `rustup`/Node/pnpm if missing; `gnome-keyring` setup) and wait for them.
- [ ] **Step 2: Build in WSL** from a clone of the local repo at `pv-17-linux` in the WSL home directory; run the app under Wayland (default) and X11 (`env -u WAYLAND_DISPLAY`).
- [ ] **Step 3: Record**: window opens, tray shows or not, auto sync toggle message in each session (expected: not supported in both), manual send/receive with the Windows host via a manually added address. Anything not observed is **not verified**.

### Task 6: Verification doc and ticket

- [ ] **Step 1: Write `docs/verification/PV-17.md`**: what was built, CI run table, per-session results read from logs, WSL results labelled "WSL2/WSLg on Windows", the macOS run, the `macos.yml` scope change, limitations from the spec as observed. Format with `pnpm exec biome format --write`, diff for whitespace-only changes, `pnpm lint`.
- [ ] **Step 2: Update the Notion PV-17 ticket**: evidence, checked acceptance items that have evidence, status Review (not Done).
