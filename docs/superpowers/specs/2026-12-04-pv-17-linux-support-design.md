# PV-17 Linux X11 & Wayland Support — Design

## Intent

Make Pastevia build and run on Linux under both X11 and Wayland with the same text-only feature set as the Windows MVP: pairing, manual send/receive, auto sync, tray and settings. Auto sync is offered only where the desktop can really report clipboard changes; everywhere else the app says so and manual send/receive keeps working. The ticket (FR-01, FR-05) asks for capability detection, an adapter and a manual fallback, with X11 and Wayland tested separately and the real limitations recorded.

## Goals

- Linux code paths for every piece that is Windows/macOS-only today:
  - identity key store (today: `"key store unavailable"`, so nothing works on Linux),
  - clipboard watcher for auto sync, event-driven, per display server,
  - capability detection that decides whether auto sync is possible on this session,
  - system UI language (today: always `En`),
  - default device name (today: `COMPUTERNAME`, absent on Linux, so every machine is named "Pastevia"),
  - background clipboard read/write on Wayland.
- A distinct "not supported on this desktop" result when auto sync cannot work, shown in the UI with manual send/receive still available.
- A CI workflow on `ubuntu-24.04` that runs the real gates and the real-system tests under three separate sessions (X11, Wayland with data-control, Wayland without data-control), and builds `.deb` and `.AppImage`.
- A WSL2/WSLg run of the real app on the owner's Windows PC (window, tray, capability result under X11 and under Wayland).
- `docs/verification/PV-17.md` with the actual results and the actual limitations.

## Non-goals

- iOS (PV-21), cross-desktop interoperability testing (PV-18).
- Packaging for Flatpak, Snap, RPM or distribution repositories; package signing.
- A firewall rule equivalent to the Windows NSIS rule.
- Any new feature or UI change beyond the "not supported" message.
- Auto sync on Wayland compositors without a data-control protocol (GNOME/Mutter, Weston/WSLg).

## Anti-goals

- Claiming auto sync on a session that cannot report clipboard changes. The toggle must fail with the "not supported" reason, never appear to work.
- Claiming a Linux result that was not produced on Linux. WSL2/WSLg results are labelled "WSL2/WSLg on Windows", never "desktop Linux". A gate that did not run is reported as not verified.
- Reading text that a password manager marked as secret.
- Logging or persisting clipboard content, in code or in CI logs.
- A file-based key store fallback (it would weaken key storage; same owner decision as PV-16).

## Constraints

- AGENTS.md: no code comments, traits for native APIs, mocks for system and network in unit tests, coverage ≥ 95 % on `src-app` and `src-core`.
- Native files that only compile on one OS are excluded from `cargo cov`, as `win32.rs`, `mac.rs`, `credential.rs` and `keychain.rs` are today; their logic that can be pure lives in shared, tested files.
- Prefer crates already in `Cargo.lock`: `x11rb` 0.13 and `zbus` 5 are there. New Wayland crates come in with `arboard`'s `wayland-data-control` feature; reuse the same crates and versions for the watcher.
- Owner decision: one approval covers every commit and push to the feature branch `pv-17-linux` (never `main`) in this session, at most 6 CI runs. A gate that cannot run on the runner stops the loop: it is reported as **not verified** and the ticket goes to Review, rather than more runs.
- Owner decision: `.github/workflows/macos.yml` gets `branches-ignore: [pv-17-linux]` on `push`, so pushes to this branch do not start macOS runs (×10 minutes, frequent queue failures). macOS is run once at the end through `workflow_dispatch` on `pv-17-linux` to catch regressions in shared files; that run is counted apart from the 6 Linux runs. The workflow change is reported as a scope change in `PV-17.md`.
- Owner decision for WSL2: the builder writes the commands; the owner runs the parts that need `sudo` or a keyring password; the builder runs the rest. `.wslconfig` and the Windows firewall are not changed. WSL is in NAT mode, so mDNS discovery cannot reach the host; manual send/receive is tried with a manually added address, and if the firewall blocks it the result is **not verified**.
- The repo is private; Linux runner minutes count ×1. The workflow uses a Rust cache and runs only when relevant paths change.

## Approaches

### Evidence

| Option                           | Trade-off                                                                                          | Picked  |
| -------------------------------- | -------------------------------------------------------------------------------------------------- | ------- |
| A. CI `ubuntu-24.04` + WSL2/WSLg | Real X11, real Wayland with and without data-control, plus a real app window; no desktop GNOME/KDE | **Yes** |
| B. CI only                       | Cheap and repeatable; nobody sees the real GUI                                                     | No      |
| C. WSL2 only                     | No CI minutes; no Wayland data-control, so the Wayland auto path has no evidence                   | No      |

### Watcher

| Option                                                              | Trade-off                                                                                                                          | Picked  |
| ------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------- | ------- |
| A. Event-driven per backend: XFixes on X11, data-control on Wayland | Reads only on change; can skip secrets before reading; two native backends excluded from coverage                                  | **Yes** |
| B. Poll text through `arboard` every 250 ms and compare a hash      | One backend; reads clipboard content (passwords included) constantly, cannot see the secret hint, misses a repeated identical copy | No      |
| C. Run external tools (`wl-paste --watch`, `clipnotify`)            | User must install them; process management; no better detection                                                                    | No      |

## Design

### Capability detection — shared, tested

- A pure function picks the backend from the session:
  - `WAYLAND_DISPLAY` set → Wayland. Auto sync is supported only if the compositor advertises `ext_data_control_manager_v1` or `zwlr_data_control_manager_v1`. Otherwise → not supported. No fallback to XWayland.
  - Else `DISPLAY` set → X11. Supported only if the X server has the XFixes extension and is not XWayland (no `XWAYLAND` extension). Builder's call: XWayland forwards clipboard changes from Wayland or Windows clients only when an X window has focus, so a background X11 watcher there would look on and miss copies; it is reported as not supported.
  - Else → not supported.
- Inputs (env values, advertised globals, extension present) are passed in, so every branch is unit-tested on all platforms. Only the probing that gathers them is native.

### Watcher — `src-core/src/watcher/linux.rs` (Linux only)

- `LinuxWatcher` with the same public shape as `WindowsWatcher`/`MacWatcher`: `start(on_change) -> Result<Self, ClipboardError>`, `stop(self)`, stop on drop; exported as `PlatformWatcher`.
- X11: a hidden window subscribes to `XFixesSelectSelectionInput` on `CLIPBOARD`; each `SelectionNotify` sends a signal into the existing `debounce`.
- Wayland: binds the data-control manager and a data device on the first seat; each `selection` event with a non-null offer sends a signal.
- `start` returns a dedicated "not supported" error when detection says not supported, and the existing start-failed error for any other failure.
- The read step checks the offered MIME types first: if `x-kde-passwordManagerHint` is present, it skips without reading the text (the convention KeePassXC and KDE use; counterpart of macOS concealed types and Windows exclusion formats). The rule is a pure function in `watcher.rs`, tested everywhere. Text is then read through `SystemClipboard`.
- Dependencies: `x11rb` with the `xfixes` feature; `wayland-client` and the data-control protocol crates at the versions `arboard`'s `wayland-data-control` feature locks.

### Clipboard — `src-core/src/clipboard/system.rs`

- Enable `arboard`'s `wayland-data-control` feature on Linux so a background app can read and write on Wayland compositors that support it.
- `write_text_no_cloud` on Linux keeps calling `write_text` (Linux has no cloud clipboard).
- Builder's call: on X11 and Wayland the app that owns the clipboard must stay alive to serve it, and `lib.rs` today creates a `SystemClipboard` per write and drops it at once, so received text would vanish without a clipboard manager. On Linux the app keeps one long-lived `SystemClipboard` for writes (Tauri managed state). A real-system test writes, drops nothing, and reads the text back from a second process.
- Detection only counts `ext_data_control_manager_v1` as supported if the locked `wl-clipboard-rs` can also read through it; otherwise only `zwlr_data_control_manager_v1` counts.

### Key store — `src-core/src/keystore/secret_service.rs` (Linux only)

- `SecretServiceStore` implements `SecretStore` over the freedesktop Secret Service D-Bus API (gnome-keyring, KWallet) in the default collection, with attributes `service=pastevia`, `account=device-identity`.
- `load`: no item → `Ok(None)`; locked collection → unlock request; any failure (no Secret Service, unlock refused) → `Err(StoreError::Io)`.
- `save`: create or replace the item; failure → `Err(StoreError::Io)`.
- No Secret Service (headless, plain WSL) → `"key store unavailable"`, as today. No file fallback.
- One `#[ignore]` round-trip test against the real service, mirroring `keychain_round_trip`.

### UI fallback

- New backend error string `"auto sync not supported"`, returned by `set_auto_sync` when the watcher reports not supported. All other failures keep `"auto sync unavailable"`.
- Builder's call: only the toggle in the window shows the new message. Start-up restore and the tray toggle keep today's behaviour (tray status "Can't turn on Auto Sync"); the saved `auto_sync` setting is not cleared, so moving back to a supported session turns it on again. Wider changes to the status model are out of scope.
- New i18n entries: Thai `"เดสก์ท็อปนี้ไม่รองรับ Auto Sync — ส่ง/รับเองได้ตามปกติ"`, English `"This desktop doesn't support Auto Sync — manual send and receive still work"`. Tested in `src-app`.

### Language and device name

- `Lang::from_tag` also accepts POSIX locale forms (`th_TH.UTF-8`, `th_TH`, `th`).
- `Lang::system()` on Linux reads `LC_ALL`, then `LC_MESSAGES`, then `LANG`, first non-empty wins.
- `computer_name()` on Linux reads `/proc/sys/kernel/hostname` and passes it to the existing `display_name`.

### Tray and window

No code change expected: the tray is Tauri's `libayatana-appindicator` path. Whether it shows depends on the desktop (GNOME needs the AppIndicator extension). Checked on WSLg only; recorded as a limitation.

### CI — `.github/workflows/linux.yml`

- Runner `ubuntu-24.04`. Triggers: `push` filtered to `src-core/**`, `src-app/**`, `package.json`, `pnpm-lock.yaml` and the workflow file; plus `workflow_dispatch`.
- Install Tauri's Linux build packages plus `xvfb`, `sway`, `weston`, `gnome-keyring`, `dbus-x11`.
- Steps, each its own step: pnpm install, `pnpm lint`, `pnpm test`, `pnpm build`; in `src-core`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo cov`; then the ignored real-system tests three times, once per session:
  1. X11: under `xvfb-run`;
  2. Wayland with data-control: under headless `sway`;
  3. Wayland without data-control: under headless `weston`, where the watcher test asserts the "not supported" result;
  - the key store test runs inside `dbus-run-session` with an unlocked `gnome-keyring-daemon`;
  - then `pnpm tauri build --bundles deb,appimage` and upload both as artifacts.
- No step prints clipboard content or secrets.

### WSL2/WSLg run

- Ubuntu 24.04 in WSL2 with WSLg. Build and run the app under Wayland (WSLg default) and under X11 (`WAYLAND_DISPLAY` unset). Record: window opens, tray shows or not, auto sync toggle result in each session, manual send/receive to the Windows host.

### Limitations to record (expected; the doc states only what was observed)

- No desktop GNOME, KDE or wlroots machine; no two-Linux-device test.
- GNOME/Mutter and Weston (including WSLg) have no data-control protocol: auto sync is not supported there; manual only.
- No Secret Service → nothing works ("key store unavailable"); plain WSL needs `gnome-keyring` set up.
- Tray depends on the desktop's AppIndicator support.
- Only x86_64 is built and tested.

## Left to the builder

- Exact crate features, the Secret Service crate (or direct `zbus` calls), and the minimal unsafe surface.
- How each backend is woken on `stop` (closing the connection, a self-pipe, a timeout).
- The `cov` ignore regex additions (`watcher.linux\.rs$`, `keystore.secret_service\.rs$`).
- Whether the bundle config needs a `linux` section for `.deb`/`.AppImage`; add only what the build demands.
- The exact headless `sway`/`weston` invocation in CI.
