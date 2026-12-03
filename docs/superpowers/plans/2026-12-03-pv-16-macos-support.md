# PV-16 macOS Support Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Pastevia builds, tests and bundles on macOS, with Keychain identity storage, a polling clipboard watcher, a current-host-only clipboard write and macOS language/device name, all evidenced by a GitHub Actions `macos-14` run.

**Architecture:** Pure logic (`Lang::from_tag`, `poll_changes`, `is_concealed`) lives in shared files and is tested on Windows. Thin macOS-only native files (`keystore/keychain.rs`, `watcher/mac.rs`, the macOS branch of `clipboard/system.rs`) call `security-framework` and `objc2-app-kit`; they are excluded from `cargo cov` like their Windows counterparts and are proven by `#[ignore]` tests run on the macOS runner.

**Tech Stack:** Rust 2024, Tauri 2, `arboard` 3.7, `security-framework`, `objc2-app-kit`/`objc2-foundation` 0.3, GitHub Actions `macos-14`.

**Spec:** `docs/superpowers/specs/2026-12-03-pv-16-macos-support-design.md`

## Global Constraints

- No code comments in code or config (AGENTS.md); `biome-ignore` and similar tool directives only.
- Coverage ≥ 95 % lines on `src-app` (`pnpm test`) and `src-core` (`cargo cov`).
- Nothing about macOS is claimed from the Windows machine. A gate not run on the runner is **not verified**.
- No clipboard content or secret in any log, CI output or file.
- Keychain: service `pastevia`, account `device-identity`.
- Poll interval 250 ms; existing debounce `QUIET` 150 ms unchanged.
- Concealed types: `org.nspasteboard.ConcealedType`, `org.nspasteboard.TransientType`.
- Thai tag rule: `th` or `th-*` → `Lang::Th`, else `Lang::En`.
- Commits and pushes only to branch `pv-16-macos`, never `main`; at most 6 CI runs; a gate that cannot run on the runner stops the loop and is reported not verified.
- New dependencies only under `[target.'cfg(target_os = "macos")'.dependencies]`.

## Review Focus

1. The pasteboard count changes while the watcher is stopping: the poll thread must exit and `stop()` must return, not hang. Test: `poll_stops_when_flag_set` and `poll_stops_when_receiver_dropped` (Task 1).
2. Rapid copies between two polls (count jumps by more than 1): one signal, not one per step. Test: `count_jump_gives_one_signal` (Task 1).
3. Pasteboard holds a concealed type alongside plain text (password manager copy): skipped. Test: `concealed_alongside_text_is_concealed` (Task 1).
4. Language tags with region/script (`th-TH`, `th-Thai-TH`, `TH`, `tha`, empty): only `th` and `th-*` map to Thai; case as macOS returns it (lowercase). Test: `from_tag_rules` (Task 1).
5. Keychain item absent on first run vs. any other Keychain error: absent creates a new identity; other errors surface `key store unavailable`, never overwrite. Test: `keychain_round_trip` on the runner (Task 2).

---

### Task 1: Shared pure logic

**Files:**

- Modify: `src-core/src/i18n.rs` (add `from_tag`, tests)
- Modify: `src-core/src/watcher.rs` (add `POLL_EVERY`, `poll_changes`, `is_concealed`, tests)

**Interfaces:**

- Produces:
  - `impl Lang { pub fn from_tag(tag: &str) -> Lang }`
  - `pub const POLL_EVERY: Duration` = 250 ms
  - `pub fn poll_changes(mut count: impl FnMut() -> isize, every: Duration, stop: &AtomicBool, signal: Sender<()>)`
  - `pub fn is_concealed<'a>(types: impl IntoIterator<Item = &'a str>) -> bool`

- [ ] **Step 1: Write the failing tests**

```text
i18n::tests::from_tag_rules
  from_tag("th") == Th; from_tag("th-TH") == Th; from_tag("th-Thai-TH") == Th
  from_tag("en-US") == En; from_tag("") == En; from_tag("tha") == En; from_tag("TH") == En
watcher::tests::poll_interval_is_250_ms        POLL_EVERY == 250 ms
watcher::tests::count_change_gives_one_signal  counts [1,1,2,2,2] → exactly 1 signal
watcher::tests::count_jump_gives_one_signal    counts [1,5] → exactly 1 signal
watcher::tests::first_read_is_baseline         counts [7,7,7] → 0 signals
watcher::tests::poll_stops_when_flag_set       count fn sets stop on 3rd call → returns
watcher::tests::poll_stops_when_receiver_dropped  receiver dropped, count changes → returns
watcher::tests::concealed_rules
  is_concealed(["public.utf8-plain-text"]) == false
  is_concealed(["org.nspasteboard.ConcealedType"]) == true
  is_concealed(["org.nspasteboard.TransientType"]) == true
  is_concealed([]) == false
watcher::tests::concealed_alongside_text_is_concealed
  is_concealed(["public.utf8-plain-text", "org.nspasteboard.ConcealedType"]) == true
```

Tests drive `poll_changes` with a `Duration::from_millis(1)` interval and a count closure over a `Vec`; once the vector is exhausted the closure sets `stop`.

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test --lib from_tag` and `cargo test --lib watcher::` in `src-core`
Expected: compile error, `from_tag` / `poll_changes` / `is_concealed` not found.

- [ ] **Step 3: Implement**

`poll_changes`: read the count once as baseline; loop while `!stop.load(Relaxed)`: sleep `every`, read count, if different from last → update last, `signal.send(())`, return if send fails.

- [ ] **Step 4: Run to verify they pass**

Run: `cargo test` in `src-core`
Expected: `test result: ok.` with the new tests counted, 0 failed.

- [ ] **Step 5: Gates**

Run each: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo cov`
Expected: no diff, no warnings, line coverage ≥ 95 %.

### Task 2: macOS native code and wiring

Compiles only on macOS: there is no local compile check. A local `cargo check --target aarch64-apple-darwin` may be tried once; if `ring` fails to build without the Apple SDK, drop it and rely on Task 3. Windows gates must stay green after this task.

**Files:**

- Modify: `src-core/Cargo.toml` (macOS target deps)
- Create: `src-core/src/keystore/keychain.rs`
- Modify: `src-core/src/keystore.rs` (`#[cfg(target_os = "macos")] pub mod keychain;`)
- Create: `src-core/src/watcher/mac.rs`
- Modify: `src-core/src/watcher.rs` (module + `PlatformWatcher` alias for both OSes)
- Modify: `src-core/src/clipboard/system.rs` (macOS branch of `write_text_no_cloud`, ignored test)
- Modify: `src-core/src/i18n.rs` (`Lang::system` macOS branch)
- Modify: `src-core/src/lib.rs` (`computer_name`, `load_trust`, watcher cfgs, `PlatformWatcher`)
- Modify: `src-core/.cargo/config.toml` (cov ignore: `watcher.mac\.rs$`, `keystore.keychain\.rs$`)

**Interfaces:**

- Consumes: `Lang::from_tag`, `POLL_EVERY`, `poll_changes`, `is_concealed`, `debounce`, `QUIET` (Task 1); `SecretStore`, `StoreError`, `load_or_create` (existing).
- Produces:
  - `pub struct KeychainStore` with `pub fn new(service: &'static str, account: &'static str) -> Self`; `pub const IDENTITY_SERVICE: &str = "pastevia"`, `pub const IDENTITY_ACCOUNT: &str = "device-identity"`; `impl SecretStore`.
  - `pub struct MacWatcher` with `pub fn start(on_change: impl FnMut(String) + Send + 'static) -> Result<Self, ClipboardError>`, `pub fn stop(self)`, `Drop` sets the stop flag and joins.
  - `watcher::PlatformWatcher` = `WindowsWatcher` on Windows, `MacWatcher` on macOS.

- [ ] **Step 1: Dependencies**

`security-framework` (current major), `objc2`, `objc2-foundation`, `objc2-app-kit` 0.3 with only the features the code needs (`NSPasteboard`, `NSString`, `NSArray`, `NSLocale`, `NSHost`), all under the macOS target table. Run `cargo tree -e normal --target aarch64-apple-darwin -i objc2-app-kit` to confirm the same 0.3.2 as `arboard`, not a second copy.

- [ ] **Step 2: `KeychainStore`**

`load`: `get_generic_password(service, account)`; `errSecItemNotFound` (-25300) → `Ok(None)`; other error → `Err(StoreError::Io)`. `save`: `set_generic_password`; error → `Err(StoreError::Io)`. Test, `#[ignore = "touches the real macOS Keychain"]`:

```text
keychain::tests::keychain_round_trip
  delete test item (service "pastevia-test"); load() == Ok(None)
  a = load_or_create; b = load_or_create; a.fingerprint() == b.fingerprint()
  delete; load() == Ok(None)
```

- [ ] **Step 3: `MacWatcher`**

Poll thread: `poll_changes(|| generalPasteboard().changeCount(), POLL_EVERY, &stop, tx)`. Debounce thread: `debounce(rx, QUIET, read_unless_concealed, on_change)` where `read_unless_concealed` returns `Ok(None)` when `is_concealed` over the pasteboard's `types()` is true, else reads text through `SystemClipboard`. `start` returns `Err(ClipboardError::Unavailable("watcher start failed"))` if a thread cannot spawn. Ignored tests, `#[ignore = "uses the real macOS pasteboard"]`, saving and restoring the clipboard:

```text
mac::tests::reports_a_copy        write "pv16-watch" → on_change receives it within 2 s
mac::tests::skips_concealed       write text + ConcealedType marker → nothing within 1 s
mac::tests::stop_returns          start then stop → returns within 1 s
```

- [ ] **Step 4: `write_text_no_cloud` on macOS**

`generalPasteboard()`, `prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly)`, `setString_forType(text, NSPasteboardTypeString)`; `false` → `Err(ClipboardError::Unavailable("clipboard write failed"))`. Ignored test `system::tests::no_cloud_write_reads_back`: write via `write_text_no_cloud`, `read_text` equals it, restore.

- [ ] **Step 5: Language and device name**

`Lang::system()` macOS: first of `NSLocale::preferredLanguages()` → `from_tag`; none → `En`. `computer_name()` macOS: `display_name(NSHost::currentHost().localizedName().map(|s| s.to_string()))`. Other non-Windows targets unchanged.

- [ ] **Step 6: Wiring in `lib.rs`**

`Watcher` holds `Option<watcher::PlatformWatcher>`; every `cfg(windows)` on `Watcher`, `switch_auto_sync`, `shutdown` and `app.manage(Watcher…)` becomes `cfg(any(windows, target_os = "macos"))`, the fallback `cfg(not(any(windows, target_os = "macos")))`. `load_trust` adds a macOS branch with `KeychainStore::new(IDENTITY_SERVICE, IDENTITY_ACCOUNT)`.

- [ ] **Step 7: Windows gates**

Run each in `src-core`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo cov`. Expected: all green, coverage ≥ 95 %. Then `pnpm lint`, `pnpm test`, `pnpm build` at the root.

### Task 3: macOS CI and the runs

**Files:**

- Create: `.github/workflows/macos.yml`

**Interfaces:** Consumes the whole crate; produces the run URL, step results and the `.dmg` artifact for Task 4.

- [ ] **Step 1: Workflow**

`runs-on: macos-14`; `on: push` (paths `src-core/**`, `src-app/**`, `package.json`, `pnpm-lock.yaml`, `.github/workflows/macos.yml`) and `workflow_dispatch`; `permissions: contents: read`. Steps, one command each: checkout; `pnpm/action-setup`; `actions/setup-node` with pnpm cache; `dtolnay/rust-toolchain@stable` with `llvm-tools-preview`; `taiki-e/install-action` for `cargo-llvm-cov`; `Swatinem/rust-cache` on `src-core`; `pnpm install --frozen-lockfile`; `pnpm lint`; `pnpm test`; `pnpm build`; then in `src-core`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo test -- --ignored --test-threads=1`, `cargo cov`; `pnpm tauri build --bundles dmg`; `actions/upload-artifact` for `src-core/target/release/bundle/dmg/*.dmg`. Each step `timeout-minutes` set so a hung Keychain prompt fails the step instead of burning the quota. `pnpm lint` must pass on the YAML file too.

- [ ] **Step 2: Commit and push to `pv-16-macos`**

Owner-approved for this session. `git switch -c pv-16-macos`, commit Tasks 1–3, `git push -u origin pv-16-macos`. Commit message ends with the attribution line from the session.

- [ ] **Step 3: Read the run**

`gh run watch` (background) then `gh run view <id> --log-failed` on failure. Record each step's result and the test counts (`test result: ok. N passed`). On failure: fix, commit, push; stop at 6 runs, or at once for a gate the runner cannot run (report not verified).

### Task 4: Verification doc and spike findings

**Files:**

- Create: `docs/verification/PV-16.md`

- [ ] **Step 1: Write the report**

Sections: environment (runner image and macOS version as printed by the run, Rust/Node versions), each gate with command and result line read from the run log and the run URL, `.dmg` artifact name and size, signing spike findings (Gatekeeper behaviour of an unsigned download; what Developer ID + `notarytool` would need), and the limitations from the spec, keeping only those still true. Nothing marked passed that the log does not show.

- [ ] **Step 2: Format and lint**

`pnpm exec biome format --write docs/verification/PV-16.md`, diff shows whitespace only, then `pnpm lint`.

- [ ] **Step 3: Commit and push to `pv-16-macos`**, then update the PV-16 Notion page Evidence section and set Status to Review.
