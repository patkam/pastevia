# PV-16 macOS Support — Design

## Intent

Make Pastevia build and run on macOS with the same text-only feature set as the Windows MVP: pairing, manual send/receive, auto sync, tray and settings. The owner has no Mac and no Apple Developer account, so all macOS evidence comes from a GitHub Actions `macos-14` (Apple Silicon) runner. The ticket can reach Review, not Done: a GUI, tray and two-device test on a real desktop Mac stays open.

## Goals

- macOS code paths for every piece that is Windows-only today:
  - identity key store (today: `"key store unavailable"`, so nothing works on macOS),
  - clipboard watcher for auto sync (today: auto sync errors),
  - system UI language (today: always `En`),
  - default device name (today: `COMPUTERNAME`, absent on macOS, so every Mac is named "Pastevia").
- A CI workflow on `macos-14` that runs the real gates and the real-system tests, and builds an unsigned `.dmg`.
- A signing/notarization spike written down as findings, not implemented.
- `docs/verification/PV-16.md` with the actual CI results and the actual limitations.

## Non-goals

- Code signing, notarization, Developer ID, App Store.
- Linux (PV-17), iOS (PV-21).
- Any new feature or UI change.
- An equivalent of the Windows NSIS firewall rule.

## Anti-goals

- Claiming a macOS result that was not produced on macOS. Nothing about macOS is verified on the Windows machine; a gate that did not run on the runner is reported as not verified.
- Logging or persisting clipboard content, in code or in CI logs.
- Reading text another app marked as concealed or transient.

## Constraints

- AGENTS.md: no code comments, traits for native APIs, mocks for system and network in unit tests, coverage ≥ 95 % on `src-app` and `src-core`.
- Native files that only compile on one OS are excluded from `cargo cov`, as `win32.rs` and `credential.rs` are today; their logic that can be pure lives in shared, tested files.
- The repo is private: macOS runner minutes count ×10 against the monthly quota. The workflow uses a Rust cache and runs only when relevant paths change.
- CI runs need a pushed branch. Owner decision: one approval covers every commit and push to the feature branch `pv-16-macos` (never `main`) in this session, at most 6 CI runs. A gate that cannot run on the runner (for example a Keychain prompt that hangs) stops the loop: it is reported as **not verified** and the ticket goes to Review, rather than more runs.

## Approaches

| Option                                      | Trade-off                                                                     | Picked                                                     |
| ------------------------------------------- | ----------------------------------------------------------------------------- | ---------------------------------------------------------- |
| A. GitHub Actions `macos-14` runner         | Real macOS build and tests; costs runner minutes; no GUI/tray/two-device test | **Yes** — the only way to get macOS evidence without a Mac |
| B. Write macOS code, no CI                  | Code never compiled; no evidence; violates the acceptance criteria            | No                                                         |
| C. Park the ticket, write only a gap report | No progress on the code                                                       | No                                                         |

## Design

### Key store — `src-core/src/keystore/keychain.rs` (macOS only)

- `KeychainStore` implements the existing `SecretStore` trait with `security-framework` generic passwords: service `pastevia`, account `device-identity`.
- `load`: item not found (`errSecItemNotFound`) → `Ok(None)`; any other error → `Err(StoreError::Io)`.
- `save`: `set_generic_password`; error → `Err(StoreError::Io)`.
- `lib.rs` `load_trust` uses it under `cfg(target_os = "macos")`; other non-Windows targets keep `"key store unavailable"`.
- One `#[ignore]` round-trip test against the real Keychain, run on the runner with `--ignored`, mirroring `credential_round_trip`.
- New dependency: `security-framework` under `[target.'cfg(target_os = "macos")'.dependencies]`.

### Clipboard watcher — `src-core/src/watcher/mac.rs` (macOS only)

- macOS has no clipboard-change event. `MacWatcher` polls `NSPasteboard.generalPasteboard.changeCount` every 250 ms on one thread and sends a signal into the existing `debounce` on a second thread, exactly as `WindowsWatcher` does.
- Shared, tested logic in `watcher.rs`:
  - `poll_changes(count: impl FnMut() -> isize, every: Duration, stop: &AtomicBool, signal: Sender<()>)`: emits one signal per change of the count, returns when `stop` is set or the receiver is gone;
  - `is_concealed(types: &[&str]) -> bool`: true when the pasteboard holds `org.nspasteboard.ConcealedType` or `org.nspasteboard.TransientType` (the nspasteboard.org convention password managers use).
- The read step skips concealed or transient content before reading the text, the counterpart of `marked_sensitive` on Windows.
- Same public shape as `WindowsWatcher`: `start(on_change) -> Result<Self, ClipboardError>`, `stop(self)`, stop on drop. `lib.rs` uses one alias `PlatformWatcher`; the `cfg(windows)` guards around the watcher become `cfg(any(windows, target_os = "macos"))`.
- Dependencies: `objc2-app-kit` and `objc2-foundation` 0.3 (already in the lock file through `arboard`), with only the `NSPasteboard` and `NSString`/`NSArray` features.

### Synced text stays on this Mac — `src-core/src/clipboard/system.rs`

- Builder's call, accepted by the owner: `write_text_no_cloud` on macOS writes through `NSPasteboard` after `prepareForNewContentsWithOptions(NSPasteboardContentsCurrentHostOnly)` (macOS 10.12+), so text received from a peer does not travel on through Universal Clipboard. This is the counterpart of the Windows cloud-clipboard exclusion.
- Proof: one `#[ignore]` test on the runner that writes through it and reads the same text back with `arboard`. Whether Handoff really withholds it needs two Apple devices and is not claimed.

### Language and device name

- `Lang::from_tag(tag: &str) -> Lang`: `th` or `th-*` → `Th`, else `En`. Tested everywhere.
- `Lang::system()` on macOS reads the first of `NSLocale.preferredLanguages` and passes it to `from_tag`.
- `computer_name()` on macOS passes `NSHost.currentHost.localizedName` to the existing `display_name`.

### Tray and window

No code change expected: the tray, menu and close-to-tray paths are Tauri APIs and already cross-platform. Whether they behave right on macOS is a manual test that CI cannot run; it is listed as a limitation.

### CI — `.github/workflows/macos.yml`

- Runner `macos-14`. Triggers: `push` on any branch, filtered to `src-core/**`, `src-app/**`, `package.json`, `pnpm-lock.yaml` and the workflow file; plus `workflow_dispatch`.
- Steps, each its own step so the log shows each result:
  1. checkout, pnpm, Node, Rust stable with `llvm-tools-preview`, `cargo-llvm-cov`, Rust cache;
  2. `pnpm install --frozen-lockfile`, `pnpm lint`, `pnpm test`, `pnpm build`;
  3. in `src-core`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo test -- --ignored` (real clipboard, real Keychain, real watcher), `cargo cov`;
  4. `pnpm tauri build --bundles dmg`, upload the `.dmg` as an artifact.
- No step prints clipboard content or secrets. The ignored tests save and restore the clipboard, as the Windows ones do.

### Signing spike

Written into `PV-16.md`, not implemented:

- what an unsigned build does on download (Gatekeeper quarantine, the "Open anyway" path);
- what Developer ID signing and `notarytool` would need: the account, a certificate and an app-specific password stored as repository secrets, plus the Tauri `macOS.signingIdentity` settings;
- the hardened-runtime entitlements a LAN server needs, if any (to be confirmed, not guessed).

### Limitations to record (expected; the doc states only what was observed)

- No GUI, tray, Dock or two-device test on a desktop Mac.
- macOS application firewall: no rule is installed; an unsigned app may be prompted or blocked for incoming connections. No equivalent of the Windows Private-network-only rule.
- Keychain access is tied to the app's code signature. An unsigned build has a new signature each version, so macOS asks "allow access" after every update; Deny gives "key store unavailable". Owner decision: record as a limitation, no UI change, no file-based fallback (it would weaken key storage). Signing with a Developer ID removes it.
- Polling adds up to 250 ms of latency before the 150 ms debounce.
- Intel Macs are not built or tested.

## Left to the builder

- Exact `objc2` feature names and the minimal unsafe surface.
- Whether `security-framework` 3.x's `passwords` API needs a feature flag.
- The `cov` ignore regex additions (`watcher.mac\.rs$`, `keystore.keychain\.rs$`).
- Whether the bundle config needs a `macOS` section for the `dmg` to build; add only what the build demands.
