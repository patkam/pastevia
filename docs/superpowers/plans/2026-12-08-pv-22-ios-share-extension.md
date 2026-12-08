# PV-22 iOS Share Extension Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Share text or one URL from any iOS app to Pastevia through a share extension, then send it from Pastevia after the user presses Send.

**Architecture:** A new `pastevia_share` app extension writes the text and a timestamp to the App Group `group.com.pastevia.app`. The Swift plugin's `takeShared` reads and removes both, returning the text only if it is at most 600 s old. Rust `take_shared` calls the plugin on all mobile targets, so the existing 2 s UI refresh shows the shared text on iOS as on Android. CI embeds the entitlements by ad-hoc signing and also ships a fallback `.ipa` without the extension.

**Tech Stack:** Swift (UIKit share extension, `UserDefaults` suite), Rust (Tauri 2 mobile), xcodegen `project.yml`, GitHub Actions `macos-latest`, Sideloadly on Windows.

**Spec:** `docs/superpowers/specs/2026-12-08-pv-22-ios-share-extension-design.md`

## Global Constraints

- No comments in code or config, Swift, plist, YAML and entitlements included; only tool-required directives.
- Coverage ≥ 95 % for `src-app` (`pnpm test`) and `src-core` (`cargo cov`).
- No shared text in any log, error string, Swift `print`/`NSLog` or rejection message; rejections use fixed labels only.
- App Group `group.com.pastevia.app`; extension bundle id `com.pastevia.app.share`; keys `shared` (String) and `sharedAt` (Double, seconds since 1970); freshness window 0–600 s inclusive.
- The extension sends nothing. Nothing is sent until the user presses Send in Pastevia.
- No UI change in `src-app`.
- No claim that iOS was tested on Windows. The device criterion is **not verified** until the owner's run.
- Branch `pv-22-ios` from `main` (`6729833`). Swift checks and the iOS build run only in CI, so commits on this branch are pushed to `origin pv-22-ios` to trigger `ios.yml` (owner approval for this is asked with the plan). `main` is not touched before phase 7.
- No local `swiftc`: a Swift check's RED and GREEN are read from the CI log of the pushed commit.

## Review Focus

1. Safari shares a URL plus the page title as plain text: the URL is kept. Pinned in Task 2 (`urlWinsOverText`).
2. A share of only spaces or new lines: nothing stored, the "nothing to share" alert shows. Pinned in Task 2 (`blankText`).
3. The phone clock moved back after a share (negative age): the text is dropped. Pinned in Task 1 (`negativeAge`).
4. Two shares before Pastevia is opened: the second one arrives, the first is gone. Pinned in Task 4 device step 6.
5. Pastevia is in the background while the user shares: the text appears within one refresh after the user returns to it. Pinned in Task 4 device step 3.

---

### Task 1: `takeShared` on iOS with a 10-minute limit

**Files:**

- Create: `src-core/plugins/pastevia-ios/ios/Sources/SharedAge.swift`
- Create: `src-core/plugins/pastevia-ios/ios/Tests/SharedAgeCheck.swift`
- Modify: `src-core/plugins/pastevia-ios/ios/Sources/PasteviaPlugin.swift`
- Modify: `src-core/src/lib.rs:138-153`
- Modify: `.github/workflows/ios.yml` (swift self-check step)

**Interfaces:**

- Produces: `func freshShared(text: String?, at: Double?, now: Double) -> String?` in `SharedAge.swift`; Swift plugin command `takeShared` resolving `{ "text": String }` or `{}`, rejecting `unavailable`; `let sharedSuite = "group.com.pastevia.app"`, `let sharedKey = "shared"`, `let sharedAtKey = "sharedAt"` in `SharedAge.swift`.

- [ ] **Step 1: Write the failing check `SharedAgeCheck.swift`** (`@main struct SharedAgeCheck`, same `check`/`exit` shape as `PasteReplyCheck.swift`, comparing `String?`):

```text
fresh0        freshShared(text: "ก", at: 1000, now: 1000)      == "ก"
fresh600      freshShared(text: "a\nb", at: 1000, now: 1600)   == "a\nb"
stale601      freshShared(text: "a", at: 1000, now: 1601)      == nil
negativeAge   freshShared(text: "a", at: 1000, now: 999)       == nil
missingAt     freshShared(text: "a", at: nil, now: 1000)       == nil
missingText   freshShared(text: nil, at: 1000, now: 1000)      == nil
emptyText     freshShared(text: "", at: 1000, now: 1000)       == nil
```

- [ ] **Step 2: Add the CI run and see it fail.** In `ios.yml` `swift self-check`, append a second command: `swiftc -parse-as-library Sources/SharedAge.swift Tests/SharedAgeCheck.swift -o "$RUNNER_TEMP/age-check" && "$RUNNER_TEMP/age-check"`. Create `SharedAge.swift` with the three constants and `freshShared` returning `nil`. Commit, push, read the run: expected `FAIL fresh0`, `FAIL fresh600`, step fails.

- [ ] **Step 3: Implement `freshShared`**: non-empty text, `at` present, `0 <= now - at <= 600`.

- [ ] **Step 4: Implement `takeShared`** in `PasteviaPlugin`: `UserDefaults(suiteName: sharedSuite)` nil → `invoke.reject("unavailable")`; else read `string(forKey: sharedKey)` and `object(forKey: sharedAtKey) as? Double`, `removeObject` for both keys, resolve `["text": t]` when `freshShared(..., now: Date().timeIntervalSince1970)` gives `t`, else `[:]`.

- [ ] **Step 5: Rust.** `take_shared` with the plugin call: `#[cfg(target_os = "android")]` → `#[cfg(mobile)]`; the empty stub: `#[cfg(not(target_os = "android"))]` → `#[cfg(desktop)]`. Run `cargo clippy --all-targets -- -D warnings` and `cargo test` in `src-core`: expected clean and `test result: ok`.

- [ ] **Step 6: Commit, push, read CI**: `ok` for all seven checks plus the six `PasteReplyCheck` lines, `cargo clippy ios` passes, build passes.

### Task 2: Share extension target

**Files:**

- Create: `src-core/gen/apple/pastevia_share/ShareViewController.swift`
- Create: `src-core/gen/apple/pastevia_share/SharePick.swift`
- Create: `src-core/gen/apple/pastevia_share/Info.plist` (generated by xcodegen from `project.yml`, committed)
- Create: `src-core/gen/apple/pastevia_share/pastevia_share.entitlements` (generated, committed)
- Create: `src-core/gen/apple/share-checks/ShareCheck.swift` (outside the target's sources: it has `@main`)
- Modify: `src-core/gen/apple/project.yml`
- Modify: `src-core/gen/apple/pastevia_iOS/pastevia_iOS.entitlements` (generated, committed)
- Modify: `.github/workflows/ios.yml` (swift self-check step)

**Interfaces:**

- Consumes: the key names and suite name from Task 1 (copied as literals in `SharePick.swift`: the extension does not link the plugin).
- Produces: `func sharedPick(url: String?, text: String?) -> String?` and `func shareMessage(languages: [String], saved: Bool) -> String` in `SharePick.swift`.

- [ ] **Step 1: Write the failing check `ShareCheck.swift`:**

```text
urlWinsOverText  sharedPick(url: "https://example.com/?a=1", text: "Example")  == "https://example.com/?a=1"
textOnly         sharedPick(url: nil, text: "สวัสดี\nบรรทัดสอง")              == "สวัสดี\nบรรทัดสอง"
emoji            sharedPick(url: nil, text: "👍🏽")                            == "👍🏽"
blankText        sharedPick(url: nil, text: " \n\t")                          == nil
blankUrlUsesText sharedPick(url: "", text: "a")                               == "a"
none             sharedPick(url: nil, text: nil)                              == nil
thaiSaved        shareMessage(languages: ["th-TH", "en"], saved: true)        == "บันทึกแล้ว เปิด Pastevia เพื่อเลือกอุปกรณ์และส่ง"
englishSaved     shareMessage(languages: ["en-US"], saved: true)              == "Saved. Open Pastevia to choose a device and send."
thaiNothing      shareMessage(languages: ["th"], saved: false)                == "ไม่มีข้อความให้แชร์"
englishNothing   shareMessage(languages: [], saved: false)                    == "Nothing to share."
```

- [ ] **Step 2: Add the CI run and see it fail.** Append to `swift self-check`: `(cd ../../../gen/apple && swiftc -parse-as-library pastevia_share/SharePick.swift share-checks/ShareCheck.swift -o "$RUNNER_TEMP/share-check" && "$RUNNER_TEMP/share-check")`. `SharePick.swift` starts with both functions returning `nil` and `""`. Commit, push: expected `FAIL urlWinsOverText` and the step fails.

- [ ] **Step 3: Implement `sharedPick`** (URL if non-blank, else text if it has a non-whitespace character; the returned text is not trimmed) **and `shareMessage`** (Thai when `languages.first` starts with `th`, the four strings above exactly).

- [ ] **Step 4: Implement `ShareViewController: UIViewController`**: in `viewDidAppear`, load the first `public.url` attachment's `absoluteString` and the first `public.plain-text` string from `extensionContext?.inputItems`, wait for both loads (`DispatchGroup`), then on the main queue: `sharedPick` → if a text and the suite opens, `set(text, forKey: "shared")`, `set(Date().timeIntervalSince1970, forKey: "sharedAt")`, alert `shareMessage(languages: Locale.preferredLanguages, saved: true)` with OK → `completeRequest(returningItems: nil)`; otherwise the `saved: false` alert with OK → `cancelRequest(withError:)` using `NSError(domain: "pastevia", code: 0)`. Alert title `Pastevia`. No logging.

- [ ] **Step 5: `project.yml`.** Add target `pastevia_share`: `type: app-extension`, `platform: iOS`, `deploymentTarget: "15.0"`, `sources: [pastevia_share]`, `info.path: pastevia_share/Info.plist` with `CFBundleDisplayName: Pastevia`, `CFBundleShortVersionString: 0.1.0`, `CFBundleVersion: "0.1.0"`, `NSExtension` = `NSExtensionPointIdentifier: com.apple.share-services`, `NSExtensionPrincipalClass: $(PRODUCT_MODULE_NAME).ShareViewController`, `NSExtensionAttributes.NSExtensionActivationRule` = `NSExtensionActivationSupportsText: true`, `NSExtensionActivationSupportsWebURLWithMaxCount: 1`; `entitlements.path: pastevia_share/pastevia_share.entitlements` with `com.apple.security.application-groups: [group.com.pastevia.app]`; settings `PRODUCT_BUNDLE_IDENTIFIER: com.pastevia.app.share`, `CODE_SIGNING_ALLOWED: NO`, `ARCHS: [arm64]`. In `pastevia_iOS`: `entitlements.properties` with the same App Group, and `dependencies: - target: pastevia_share` (embedded). Hand-write the extension `Info.plist` and both `.entitlements` files with the same content; CI's `xcodegen generate` rewrites them from `project.yml`, so `project.yml` is the source.

- [ ] **Step 6: Commit, push, read CI**: all `ShareCheck` lines `ok`, build passes, `Pastevia.app/PlugIns/pastevia_share.appex` exists (`ls` added to the build step).

### Task 3: Entitlements in the `.ipa` and the fallback `.ipa`

**Files:**

- Modify: `.github/workflows/ios.yml` (`ios build unsigned` step and artifacts)

**Interfaces:**

- Consumes: the two `.entitlements` files from Task 2; `$app` as found by the existing step.
- Produces: artifacts `pastevia-ios-ipa` (App Group, extension) and `pastevia-ios-ipa-noshare` (no extension, no entitlements).

- [ ] **Step 1: Write the failing check.** After `$app` is found, add: `codesign -d --entitlements - --xml "$app" | grep -q group.com.pastevia.app` and the same for `"$app"/PlugIns/pastevia_share.appex`. Commit, push: expected the step fails on the first `grep` (unsigned binary, no entitlements).

- [ ] **Step 2: Ad-hoc sign before the check**, inner first: `codesign -f -s - --entitlements src-core/gen/apple/pastevia_share/pastevia_share.entitlements "$app/PlugIns/pastevia_share.appex"`, then `codesign -f -s - --entitlements src-core/gen/apple/pastevia_iOS/pastevia_iOS.entitlements "$app"`.

- [ ] **Step 3: Fallback.** Copy `$app` to `$RUNNER_TEMP/noshare/Payload/`, `rm -rf` its `PlugIns`, run `codesign -f -s - "$copy"` with no `--entitlements`, then assert `! codesign -d --entitlements - --xml "$copy" | grep -q group.com.pastevia.app` and `test ! -e "$copy/PlugIns"`. Zip as `Pastevia-noshare.ipa`; upload as `pastevia-ios-ipa-noshare`.

- [ ] **Step 4: Commit, push, read CI**: both checks pass, both artifacts uploaded. The absence check on the fallback uses the same command and pattern that Step 1 proves matches the signed `$app`, so a pass means the group is gone, not that the probe is blind.

### Task 4: QR proposal, device run and verification record

**Files:**

- Create: `docs/adr/0002-qr-pairing.md`
- Create: `docs/verification/PV-22.md`

**Interfaces:**

- Consumes: artifacts from Task 3; the owner's iPhone results.

- [ ] **Step 1: Write `docs/adr/0002-qr-pairing.md`**, status Proposed, with the four points of the spec's "QR pairing proposal" section (QR carries LAN address and pairing port 47322; no trust from the QR, PV-09 code comparison stays; iOS camera permission and scanner cost; open questions). Run `pnpm exec biome format --write` on it, diff for whitespace-only changes.

- [ ] **Step 2: Owner device run** (the agent cannot drive the iPhone; the owner reports each result):
  1. Install `pastevia-ios-ipa` with Sideloadly. Record whether it installs, and whether "Pastevia" shows in the share sheet.
  2. Already paired with the Windows app (PV-21); enter the PC's address if it was lost.
  3. With Pastevia in the background: Safari → `https://example.com/?pv22=e2e` → Share → Pastevia → the saved alert. The PC Received list does not change. Switch to Pastevia: within 2 s the Send view shows the URL with Cancel. Send to the PC; Copy on the PC; `Get-Clipboard -Raw` `-ceq` the URL is `True`.
  4. Notes: `สวัสดี` plus a second line, share, open Pastevia, send; compare on the PC.
  5. Share, open Pastevia, Cancel: the PC list does not change; after 6 s the text does not come back.
  6. Share A, then share B, then open Pastevia: B shows; A never shows.
  7. Share, wait more than 10 minutes, open Pastevia: no Send view, no text.
  8. Only if step 1 fails: install `pastevia-ios-ipa-noshare`, check PV-21 send and receive once each way, record the Sideloadly message.

- [ ] **Step 3: Write `docs/verification/PV-22.md`** following `PV-20.md`/`PV-21.md`: what was built, acceptance table (share sends after confirmation; no background sync promised; results and limits recorded; device criterion with the actual result or **not verified**), environment, the device run as reported, CI run ids, gates, limitations (text in the App Group plist up to the next `takeShared`; user must open Pastevia; 7-day free-account expiry; extra App ID; group name fixed). Format with Biome and diff.

- [ ] **Step 4: Gates** (each its own command, result read): `pnpm lint`, `pnpm test`, `pnpm build`, and in `src-core`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo cov`; plus the latest `ios.yml` run on `pv-22-ios`.
