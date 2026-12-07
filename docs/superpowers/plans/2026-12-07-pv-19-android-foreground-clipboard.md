# PV-19 Android Foreground Clipboard Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Pastevia builds and runs on Android, and a phone (emulator) pairs with the Windows app and sends and receives text by hand through the real app.

**Architecture:** Shared Rust gains a send path through manually entered addresses for paired devices (TLS pinning still decides the peer). Desktop-only pieces are gated off on Android. One Kotlin Tauri plugin (`PasteviaPlugin`) in the app's own Android project provides clipboard and Android Keystore secret storage; Rust adapters implement the existing `Clipboard` and `SecretStore` traits over it.

**Tech Stack:** Rust (Tauri 2 mobile, tokio), Kotlin (Android SDK, AndroidX test), React/TS (vitest), Android emulator `Galaxy_Tab_A11` (Android 15 x86_64).

**Spec:** `docs/superpowers/specs/2026-12-07-pv-19-android-foreground-clipboard-design.md`

## Global Constraints

- No comments in code or config files, Kotlin and Gradle included (AGENTS.md); strip the comments `tauri android init` generates.
- Coverage ≥ 95 % lines for `src-app` (`pnpm test`) and `src-core` (`cargo cov`); Android-only Rust files are added to the `cov` ignore regex in `src-core/.cargo/config.toml`, logic that can be pure lives in shared tested files.
- Fixed ports stay: sync `47321`, pairing `47322`.
- No clipboard text in logs, error strings, Kotlin `Log` calls or exception messages; errors cross the bridge as fixed labels only.
- No commits before phase 7. Record `BASE` (the commit Task 1 starts from) in the ledger; close each task with `bash .claude/skills/dev/scripts/task-done-checked docs/superpowers/plans/2026-12-07-pv-19-android-foreground-clipboard.md <N> <BASE> -- <one test command>`.
- The physical-device criterion is written **not verified**; emulator results are labelled emulator.

## Review Focus

- A manual address that belongs to a different paired device must not receive the text: `send_to` refuses on fingerprint mismatch, the loop moves on. Task 1 test `send_first_skips_a_wrong_peer`.
- Many dead manual addresses must not hang the send button: whole send capped at 10 s, then `"device offline"`. Task 1 test `send_first_gives_up_after_the_limit`.
- The web view must not reach the Kotlin plugin directly: capability has no `pastevia:` permission. Task 3 test `capability_grants_no_native_plugin_command` with a widening mutation control.
- Clipboard read with the app not focused (Android 10+ returns no clip): reported as `Empty`, never a crash. Task 3 instrumented test `read_without_clip_is_empty`.
- A tampered or foreign identity file is refused as corrupt, not overwritten. Task 3 instrumented test `tampered_file_is_refused`.

---

### Task 1: Send to paired devices through manual addresses (Rust, shared)

**Files:**

- Modify: `src-core/src/commands.rs` (`send_target` replaced by `send_candidates`; new `send_first`)
- Modify: `src-core/src/lib.rs` (`send_text` uses both; new managed state `LastGood`)
- Test: `src-core/src/commands.rs` `#[cfg(test)]` module

**Interfaces:**

- Produces:
  - `pub fn send_candidates(peers: &Peers, devices: &[Device], id: &str, last: Option<SocketAddr>) -> Result<(Fingerprint, Vec<SocketAddr>), String>`
  - `pub async fn send_first<F, Fut>(addrs: &[SocketAddr], limit: Duration, send: F) -> Result<SocketAddr, String> where F: FnMut(SocketAddr) -> Fut, Fut: Future<Output = Result<(), &'static str>>`
  - `pub const SEND_LIMIT: Duration = Duration::from_secs(10);`
  - `struct LastGood(Mutex<HashMap<String, SocketAddr>>)` in `lib.rs`

Rules `send_candidates` pins: unknown or unpaired id → the existing `find_paired` errors; mDNS address present → exactly `[mdns]`; else every manual address in list order, with `last` moved to the front when it is one of them; no candidates → `Err("device offline")`.

Rules `send_first` pins: tries in order, returns the first address whose send is `Ok`; all fail → the last attempt's label; `limit` reached → `"device offline"`; empty slice → `"device offline"`.

- [ ] **Step 1: Write the failing tests**

```text
send_candidates_prefers_mdns_only
send_candidates_falls_back_to_manual_in_order
send_candidates_puts_last_good_first
send_candidates_ignores_last_good_not_in_list
send_candidates_without_any_address_is_offline
send_candidates_unpaired_is_refused
send_first_returns_first_success
send_first_skips_a_wrong_peer            (first send returns "device not trusted", second Ok → second addr)
send_first_reports_last_error_when_all_fail
send_first_gives_up_after_the_limit      (tokio paused time; send never resolves; → "device offline")
send_first_empty_is_offline
```

Replace the existing `send_target` tests with these; keep their fixtures.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test --manifest-path src-core/Cargo.toml send_`
Expected: compile errors naming `send_candidates` / `send_first`.

- [ ] **Step 3: Implement `send_candidates` and `send_first` in `commands.rs`**

`send_first` wraps the whole loop in `tokio::time::timeout(limit, …)`.

- [ ] **Step 4: Wire `send_text` in `lib.rs`**

Read `LastGood` for `id`, call `send_candidates`, then `send_first(&addrs, SEND_LIMIT, |a| sync::send_to(a, fp, …))`; on `Ok(addr)` store `addr` in `LastGood`. Manage `LastGood::default()` in `setup`.

- [ ] **Step 5: Run the tests**

Run: `cargo test --manifest-path src-core/Cargo.toml`
Expected: `test result: ok.` for the lib, 0 failed.

- [ ] **Step 6: Gates**

Run each on its own: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo cov` (in `src-core`). Expected: clean, coverage ≥ 95 %.

- [ ] **Step 7: Close the task**

`bash .claude/skills/dev/scripts/task-done-checked docs/superpowers/plans/2026-12-07-pv-19-android-foreground-clipboard.md 1 <BASE> -- cargo test --manifest-path src-core/Cargo.toml`

### Task 2: UI treats a manual address as a way to reach a paired device

**Files:**

- Modify: `src-app/App.tsx:108` (reachability), device row label
- Modify: `src-app/i18n.ts` (key `viaManual`: th `"ผ่าน IP ที่กรอก"`, en `"Via manual address"`)
- Test: `src-app/App.test.tsx` (`describe("manual send")`)

**Interfaces:**

- Consumes: `send_text` from Task 1 (unchanged signature `{ id, text }`).

Rule: a paired device's send button is enabled when the text is non-empty and (the device has an mDNS entry **or** any manual entry exists). The status label is `online` with an mDNS entry, else `viaManual` when any manual entry exists, else `offline`.

- [ ] **Step 1: Write the failing tests**

Replace `"enables send only for a paired device found by mDNS with text"` with:

```text
it("enables send through a manual entry and labels it", …)
  list_devices = [{ id: "manual-10.0.2.2:47321", addr: "10.0.2.2:47321", manual: true }]
  → findByText("ผ่าน IP ที่กรอก"); type "x"; send button enabled
it("disables send with neither an mDNS nor a manual entry", …)
  list_devices = [] → findByText("ออฟไลน์"); type "x"; send button disabled
```

Add `viaManual` to the i18n key-parity test if it enumerates keys.

- [ ] **Step 2: Run to see them fail**

Run: `pnpm test`
Expected: the new manual-entry test fails (button disabled, label missing).

- [ ] **Step 3: Implement in `App.tsx` and `i18n.ts`**

- [ ] **Step 4: Run tests and lint**

Run: `pnpm test` → all pass, coverage ≥ 95 %. Then `pnpm lint` → no errors.

- [ ] **Step 5: Close the task**

`bash .claude/skills/dev/scripts/task-done-checked docs/superpowers/plans/2026-12-07-pv-19-android-foreground-clipboard.md 2 <BASE> -- pnpm test`

### Task 3: Android build with the Kotlin adapter

**Files:**

- Create (generated, then edited): `src-core/gen/android/**` via `pnpm tauri android init`
- Modify: `src-core/gen/android/app/src/main/AndroidManifest.xml` (`android:allowBackup="false"`)
- Create: `src-core/gen/android/app/src/main/java/com/pastevia/app/PasteviaPlugin.kt`
- Create: `src-core/gen/android/app/src/main/java/com/pastevia/app/ClipboardText.kt`
- Create: `src-core/gen/android/app/src/main/java/com/pastevia/app/SecretBox.kt`
- Create: `src-core/gen/android/app/src/androidTest/java/com/pastevia/app/ClipboardTextTest.kt`
- Create: `src-core/gen/android/app/src/androidTest/java/com/pastevia/app/SecretBoxTest.kt`
- Modify: `src-core/Cargo.toml` (desktop-only: `tray-icon` feature, `tauri-plugin-single-instance`, `arboard`)
- Modify: `src-core/src/lib.rs` (desktop gating, plugin registration, Android branches)
- Modify: `src-core/src/clipboard.rs` (`clipboard_error`, Android module), create `src-core/src/clipboard/android.rs`
- Modify: `src-core/src/keystore.rs` (`store_error`, Android module), create `src-core/src/keystore/android.rs`
- Modify: `src-core/.cargo/config.toml` (add `clipboard.android\.rs$|keystore.android\.rs$` to the ignore regex)

**Interfaces:**

- Kotlin `class ClipboardText(context: Context)`: `fun read(): String?` (null when no text or no clip), `fun write(text: String)`.
- Kotlin `class SecretBox(context: Context, alias: String = "pastevia-identity", fileName: String = "identity.bin")`: `fun load(): ByteArray?` (null when no file), `fun save(secret: ByteArray)`; AES/GCM/NoPadding, 256-bit key in `AndroidKeyStore`, 12-byte IV prepended; decrypt failure throws `CorruptSecret`.
- Kotlin `@TauriPlugin class PasteviaPlugin(activity: Activity) : Plugin(activity)` with `@Command` `readText` → `{ text: String? }`, `writeText({ text })`, `loadSecret` → `{ secret: number[]? }`, `saveSecret({ secret: number[] })`. Rejections use only the labels `"empty"`, `"unavailable"`, `"corrupt"`, `"io"`.
- Rust `pub fn clipboard_error(label: &str) -> ClipboardError` (`"empty"` → `Empty`, `"unavailable"` → `Unavailable("unavailable")`, anything else → `Unavailable("unknown")`).
- Rust `pub fn store_error(label: &str) -> StoreError` (`"corrupt"` → `Corrupt`, anything else → `Io`).
- Rust (`#[cfg(target_os = "android")]`): `pub struct AndroidClipboard(PluginHandle<Wry>)`, `pub struct AndroidStore(PluginHandle<Wry>)`, plugin registered as `tauri::plugin::Builder::new("pastevia")` with `register_android_plugin("com.pastevia.app", "PasteviaPlugin")`, handle kept in managed state `Bridge(PluginHandle<Wry>)`.
- `read_clipboard` / `write_clipboard` become `async fn …(app: AppHandle, …)`; `load_trust(app: &AppHandle, data_dir: Option<&Path>)` gains an Android branch using `AndroidStore`.

- [ ] **Step 1: Write the failing Rust tests**

```text
clipboard::tests::maps_plugin_labels_to_fixed_errors     ("empty", "unavailable", "anything secret-123" → Unavailable("unknown"), no "secret-123" in Display)
keystore::tests::maps_plugin_labels_to_store_errors      ("corrupt" → Corrupt, "io" and "x" → Io)
lib.rs capability_tests::capability_grants_no_native_plugin_command
    parse capabilities/default.json, assert no permission starts with "pastevia:"
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test --manifest-path src-core/Cargo.toml maps_plugin_labels`
Expected: compile errors naming `clipboard_error` / `store_error`. The capability test passes already; run its mutation control: add `"pastevia:default"` to `capabilities/default.json`, run it, expect FAIL, revert.

- [ ] **Step 3: Implement `clipboard_error` and `store_error`, run the Rust tests**

Run: `cargo test --manifest-path src-core/Cargo.toml` → `test result: ok.`

- [ ] **Step 4: Gate desktop-only code and dependencies**

`Cargo.toml`: base `tauri = { version = "2" }`; `[target.'cfg(not(any(target_os = "android", target_os = "ios")))'.dependencies]` holds `tauri` with `tray-icon`, `tauri-plugin-single-instance`, `arboard`. `lib.rs`: tray, `show_main`, single-instance, close-to-tray, `ClipboardOwner`, `SystemClipboard` and `write_synced`'s clipboard write under `#[cfg(desktop)]`; on mobile `write_synced` writes nothing (auto sync cannot run there). Adjust `single_instance_is_the_first_plugin` so it still checks single-instance is the first plugin on desktop.

Run each: `cargo clippy --all-targets -- -D warnings`, `cargo test --manifest-path src-core/Cargo.toml`. Expected: clean, all pass.

- [ ] **Step 5: Initialise the Android project**

Run: `pnpm tauri android init` (in repo root). Strip generated comments from Kotlin, Gradle and XML files. Set `android:allowBackup="false"` on `<application>`.

- [ ] **Step 6: Write the instrumented tests (Kotlin)**

Tests run with `ActivityScenarioRule(MainActivity::class.java)` so the app has focus for clipboard reads.

```text
ClipboardTextTest.round_trips_thai_emoji_and_multiline   ("สวัสดีครับ กำลังทดสอบ", "line 1\nline 2", "line 1\r\nline 2\r\n", "😀 emoji")
ClipboardTextTest.read_without_clip_is_empty             (clearPrimaryClip, then read() == null)
SecretBoxTest.round_trips_a_secret                       (64 random bytes)
SecretBoxTest.missing_file_loads_null
SecretBoxTest.stored_file_is_not_the_plain_secret        (file bytes do not contain the secret)
SecretBoxTest.tampered_file_is_refused                   (flip one ciphertext byte → CorruptSecret; file unchanged)
```

- [ ] **Step 7: Implement `ClipboardText`, `SecretBox`, `PasteviaPlugin`; Rust `AndroidClipboard`, `AndroidStore`, `Bridge`**

Plugin and adapters only translate: commands call the two classes; Rust adapters call `run_mobile_plugin` and map rejections with `clipboard_error` / `store_error`. Register the plugin in `run()` before `setup`.

- [ ] **Step 8: Android compile gate**

Run: `cargo clippy --manifest-path src-core/Cargo.toml --target x86_64-linux-android -- -D warnings`
Expected: no warnings.

- [ ] **Step 9: Build the APK and run the instrumented tests on the emulator**

Start the emulator (`emulator -avd Galaxy_Tab_A11 -no-snapshot`), wait for `adb wait-for-device`.
Run: `pnpm tauri android build --debug --target x86_64 --apk` → APK path printed.
Run: in `src-core/gen/android`, `./gradlew connected<Flavor>DebugAndroidTest` with the flavor `build.gradle.kts` defines for x86_64 builds → `BUILD SUCCESSFUL`, 6 tests passed.

- [ ] **Step 10: Desktop gates still green**

Run each: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo cov`, `pnpm lint`. Expected: clean, coverage ≥ 95 %.

- [ ] **Step 11: Close the task**

`bash .claude/skills/dev/scripts/task-done-checked docs/superpowers/plans/2026-12-07-pv-19-android-foreground-clipboard.md 3 <BASE> -- cargo test --manifest-path src-core/Cargo.toml`

### Task 4: End-to-end emulator run and the verification record

**Files:**

- Create: `docs/verification/PV-19.md`

**Interfaces:**

- Consumes: the APK from Task 3, the Windows app with Tasks 1–3.

- [ ] **Step 1: Run the Windows app**

`pnpm tauri dev` on Windows. If the firewall blocks inbound `47321`/`47322` for the dev build, stop and ask the owner to allow it; do not change firewall rules yourself.

- [ ] **Step 2: Install and start the APK on the emulator**

`adb install -r <apk>`; `adb shell am start -n com.pastevia.app/.MainActivity`.

- [ ] **Step 3: Pair**

PC: wait for pairing. Emulator: add `10.0.2.2`, connect, both sides confirm the same code. Expected: each side lists the other as paired.

- [ ] **Step 4: Send both ways**

Host: `adb forward tcp:47331 tcp:47321`; PC adds `127.0.0.1:47331`. Send five samples each way: Thai, multi-line (`\n` and `\r\n`), URL, emoji. On the receiving side press copy, then read the clipboard back (PC: `Get-Clipboard -Raw`; emulator: paste into the app's text box). Expected: 5/5 each way, text identical.

- [ ] **Step 5: Background check**

With the app in the background (`adb shell input keyevent KEYCODE_HOME`), confirm the auto sync toggle returns the unsupported error and no clipboard read happens (no watcher code on Android; `adb logcat` shows no Pastevia clipboard access warning `Denying clipboard access`).

- [ ] **Step 6: Write `docs/verification/PV-19.md`**

Follow `PV-18.md`: environment (Windows build, emulator image, API level), each gate with its command and result line, the run table, the acceptance criteria with status (physical device **not verified**), limitations (no mDNS through emulator NAT, no `MulticastLock`, default name "Pastevia" and English, recovery via "Clear storage", manual list not persisted, no share menu, no Android CI), and the scope change reversing the PV-11 mDNS-only rule. Run `pnpm exec biome format --write docs/verification/PV-19.md`, then diff: whitespace-only changes allowed.

- [ ] **Step 7: Close the task**

`bash .claude/skills/dev/scripts/task-done-checked docs/superpowers/plans/2026-12-07-pv-19-android-foreground-clipboard.md 4 <BASE> -- pnpm test`
