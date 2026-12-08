# PV-21 iOS Manual Clipboard Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build Pastevia for iOS in CI, install it on the owner's iPhone with Sideloadly, and send and receive text by hand between the iPhone and the Windows app, with a fallback when the user denies paste.

**Architecture:** The Android plugin bridge becomes a mobile bridge: one Rust clipboard adapter calls `readText`/`writeText` on a Kotlin plugin on Android and a Swift plugin on iOS. The iOS identity uses the existing Rust `KeychainStore`. mDNS is compiled out on iOS. A new `ios.yml` workflow on `macos-latest` runs the iOS-only gates and uploads an unsigned `.ipa`.

**Tech Stack:** Rust (Tauri 2 mobile, `security-framework`), Swift (`UIPasteboard`), React/TS, GitHub Actions `macos-latest`, Sideloadly on Windows.

**Spec:** `docs/superpowers/specs/2026-12-08-pv-21-ios-manual-clipboard-design.md`

## Global Constraints

- No comments in code or config, Swift, plist, YAML and Xcode files included; only tool-required directives.
- Coverage ≥ 95 % for `src-app` (`pnpm test`) and `src-core` (`cargo cov`); iOS-only Rust files are added to the `cargo cov` ignore regex.
- No clipboard content in any log, error string, Swift `print`/`NSLog` or rejection message; rejections use fixed labels only.
- No claim that iOS was tested on Windows. Simulator or macOS-host results are named as such. The device criterion is **not verified** until the owner's run.
- Fixed ports stay: sync `47321`, pairing `47322`.
- `Info.plist` has `NSLocalNetworkUsageDescription`; no `NSBonjourServices`.
- The agent never types the owner's Apple ID or password.
- Branch `pv-21-ios` from `main` (`eb79a02`). Every iOS gate runs in CI, so commits on this branch are pushed to `origin pv-21-ios` to trigger `ios.yml` (owner approval for this is asked with the plan). `main` is not touched before phase 7.

## Review Focus

1. Paste with an empty clipboard on iOS: "clipboard has no text", never the denial message. Pinned in Task 3 (Swift self-check `noStrings`).
2. Paste denied, then the user types or pastes by hand and presses Send: the text is sent. Pinned in Task 2 (`App.test.tsx` denial test sends after the fallback).
3. A clipboard holding only an image on iOS (`hasStrings` false): same as empty. Pinned in Task 3 (`noStrings`, same input).
4. Android keeps working after the bridge rename: Android clippy and the existing instrumented tests. Pinned in Task 1 Step 6.
5. A Rust error label from the Swift plugin that Rust does not know: "clipboard unavailable: unknown", no raw text. Pinned in Task 1 (`unknown_label_maps_to_unknown`, existing) and Task 3 (fixed labels only).

---

### Task 1: Rust mobile bridge, iOS keystore, no mDNS on iOS

**Files:**

- Modify: `src-core/src/clipboard.rs` (label `denied`, module rename, tests)
- Rename: `src-core/src/clipboard/android.rs` → `src-core/src/clipboard/mobile.rs` (`AndroidClipboard` → `MobileClipboard`, `cfg(mobile)`)
- Modify: `src-core/src/keystore.rs` (`keychain` for `any(target_os = "macos", target_os = "ios")`)
- Modify: `src-core/src/lib.rs` (`Bridge` and the clipboard commands `cfg(mobile)`; `mobile_plugin()` registers Android or iOS; `load_trust` uses `KeychainStore` on iOS; `take_shared` returns `""` on iOS)
- Modify: `src-core/src/discovery/mdns.rs` (`Discovery::new` does not start mDNS on iOS)
- Modify: `src-core/Cargo.toml` (`security-framework = "3"` for `cfg(any(target_os = "macos", target_os = "ios"))`)
- Modify: `src-core/.cargo/config.toml` (ignore `clipboard.mobile\.rs$` in place of `clipboard.android\.rs$`)

**Interfaces:**

- Produces: `clipboard_error("denied") == ClipboardError::Unavailable("denied")`, displayed as `clipboard unavailable: denied` (Task 2 keys on this string).
- Produces: Rust calls plugin commands `readText` → `{ "text": string | null }` and `writeText({ "text": string })` on iOS, exactly as on Android (Task 3 implements them in Swift).
- Produces: iOS plugin registered as `api.register_ios_plugin(init_plugin_pastevia)` with `tauri::ios_plugin_binding!(init_plugin_pastevia)` (Task 3 exports the `init_plugin_pastevia` symbol).

- [ ] **Step 1: Write the failing test** in `src-core/src/clipboard.rs` tests

```rust
#[test]
fn denied_label_maps_to_denied() {
    assert_eq!(clipboard_error("denied"), ClipboardError::Unavailable("denied"));
    assert_eq!(clipboard_error("denied").to_string(), "clipboard unavailable: denied");
}
```

- [ ] **Step 2: Run** `cargo test denied_label` in `src-core`. Expected: FAIL (`left: Unavailable("unknown")`).
- [ ] **Step 3: Add the `"denied"` arm to `clipboard_error`.** Run Step 2 again. Expected: PASS.
- [ ] **Step 4: Make the bridge mobile.** Rename the adapter file and type, switch `Bridge`, `read_clipboard`, `write_clipboard` to `cfg(mobile)`, keep `take_shared` and `keystore::android` Android-only, add the iOS `take_shared` returning `Ok(String::new())`, register the iOS plugin in the same `tauri::plugin::Builder::new("pastevia")` setup, add the iOS `load_trust` branch with `KeychainStore::new(IDENTITY_SERVICE, IDENTITY_ACCOUNT)`, and set `mdns` to `None` on iOS in `Discovery::new`. Update the cov regex and the `cfg` list in `load_trust`'s fallback branch.
- [ ] **Step 5: Desktop gates on Windows.** Run in `src-core`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo cov`. Expected: all pass, `cargo cov` ≥ 95 % lines.
- [ ] **Step 6: Android regression.** Run `cargo clippy --target x86_64-linux-android -- -D warnings` with the NDK clang environment used in PV-20 (`CC_x86_64_linux_android`/`AR` pointing at NDK 30 clang), then build and install the debug APK and run `connectedDebugAndroidTest` on `Galaxy_Tab_A11`; paste and copy once in the app. Expected: clippy clean, 13 instrumented tests pass, paste and copy work.

### Task 2: Paste-denied fallback in the UI

**Files:**

- Modify: `src-app/App.tsx` (ref on `#clip-text`; on a `read_clipboard` error equal to `clipboard unavailable: denied`, focus it)
- Modify: `src-app/i18n.ts` (key `"clipboard unavailable: denied"` in both languages)
- Test: `src-app/App.test.tsx`, `src-app/i18n.test.ts` if it checks key parity

**Interfaces:**

- Consumes: the error string `clipboard unavailable: denied` from Task 1.

- [ ] **Step 1: Write the failing test** `"paste denied shows the fallback, focuses the text field, and hand-pasted text still sends"`: mock `read_clipboard` to reject with `"clipboard unavailable: denied"`; click Paste; expect the English message `iOS did not allow paste. Paste into the text field by hand.` in the alert, expect `document.activeElement` to be the `#clip-text` textarea; type `สวัสดี` and send to a paired device; expect `send_text` called with `text: "สวัสดี"`.
- [ ] **Step 2: Run** `pnpm test -- App`. Expected: FAIL (fallback text missing).
- [ ] **Step 3: Implement.** English: `iOS did not allow paste. Paste into the text field by hand.` Thai: `iOS ไม่อนุญาตให้วาง วางข้อความลงในช่องด้วยตัวเอง` Focus only for this error; other paste errors keep today's behaviour.
- [ ] **Step 4: Run** `pnpm test`, `pnpm lint`, `pnpm build`. Expected: all pass, coverage ≥ 95 %.

### Task 3: iOS project, Swift plugin and the `ios.yml` workflow

**Files:**

- Create: `.github/workflows/ios.yml`
- Create (from CI, committed): `src-core/gen/apple/**`
- Create: `src-core/gen/apple/Sources/pastevia/PasteReply.swift` (pure decision, Foundation only)
- Create: `src-core/gen/apple/Sources/pastevia/PasteviaPlugin.swift` (`UIPasteboard`, Tauri plugin, `@_cdecl("init_plugin_pastevia")`)
- Create: `src-core/gen/apple/Tests/PasteReplyCheck.swift` (assert-based self-check run on the macOS host)
- Modify: `src-core/gen/apple/pastevia_iOS/Info.plist` (`NSLocalNetworkUsageDescription`)

Exact paths under `gen/apple` follow what `tauri ios init` generates; the builder keeps the generated layout.

**Interfaces:**

- Consumes: command names and reply shape from Task 1.
- Produces: `func pasteReply(hasStrings: Bool, string: String?) -> PasteReply` with `enum PasteReply: Equatable { case empty, denied, text(String) }`.
- Produces: CI artifact `pastevia-ios-ipa` holding `Pastevia.ipa` (unsigned, `Payload/<app>.app`).

- [ ] **Step 1: Bootstrap job.** `ios.yml` gets a `workflow_dispatch` input `init` (boolean). When set, the job runs `pnpm tauri ios init --ci` and uploads `src-core/gen/apple` as artifact `gen-apple`. Commit and push the workflow; dispatch with `init=true`; `gh run download` the artifact into `src-core/gen/apple`; commit. Expected: the run is green and `gen/apple` contains an `.xcodeproj`.
- [ ] **Step 2: Write the failing self-check** `PasteReplyCheck.swift`, with `precondition` cases: `noStrings` (`hasStrings: false, string: nil` → `.empty`; also the image-only case), `denied` (`true, nil` → `.denied`), `thai` (`"สวัสดี"`), `emoji` (`"👍🏽"`), `multiline` (`"a\nb\n"`) each → `.text` with the same string. The workflow step runs `swiftc PasteReply.swift PasteReplyCheck.swift -o check && ./check`. Push. Expected: FAIL (`PasteReply.swift` missing).
- [ ] **Step 3: Implement `pasteReply` and `PasteviaPlugin`.** `readText` checks `hasStrings` first (no prompt), reads `string` only when it is true, resolves `{"text": …}` or `{"text": null}`, rejects `.denied` with the label `denied`. `writeText` sets `UIPasteboard.general.string`; a missing `text` argument rejects with `unavailable`. Add `NSLocalNetworkUsageDescription`. Push. Expected: the self-check passes.
- [ ] **Step 4: Full iOS job.** Steps on `macos-latest` (timeout 60): `cargo clippy --target aarch64-apple-ios -- -D warnings` in `src-core`; the Swift self-check; the unsigned `.ipa` build (`xcodebuild archive` with `CODE_SIGNING_ALLOWED=NO` or the `tauri ios build` equivalent, then `Payload/` zipped to `Pastevia.ipa`); upload `pastevia-ios-ipa`. Push. Expected: green run, artifact present. Record every run (including no-capacity runs) with its URL for `PV-21.md`.

### Task 4: Device run and `PV-21.md`

**Files:**

- Create: `docs/verification/PV-21.md`

- [ ] **Step 1: Hand over the install.** Give the owner the artifact link and the Sideloadly steps: install iTunes or Apple Devices, connect the iPhone, drop `Pastevia.ipa`, sign in with the Apple ID (owner types it), enable Developer Mode, trust the developer certificate in Settings > General > VPN & Device Management.
- [ ] **Step 2: Owner runs spec steps 2–7** with the Windows release build on the same Wi-Fi: pair from the iPhone to the PC address, add the iPhone address on the PC, five samples each way (Thai, multi-line, URL), copy on the receiving side, PC → iPhone again after switching to iOS Settings and back, the denial fallback, background check. The owner reports what each step shows.
- [ ] **Step 3: If PC → iPhone fails after returning from Settings,** stop and treat it as a bug (systematic debugging): restart the receiver on resume, with a test, back through Task 1 gates.
- [ ] **Step 4: Write `PV-21.md`** following `PV-19.md`/`PV-20.md`: what was built, every CI run with URL and result, the Windows gates with the result lines read from their output, the device run as reported by the owner, limitations (7-day expiry, foreground-only receive, no mDNS, default name and language, Keychain identity across reinstall as observed). Format with `pnpm exec biome format --write docs/verification/PV-21.md`, check the diff is whitespace only, run `pnpm lint`.
