# PV-20 Android Share Target Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Text or a URL shared to Pastevia from another Android app lands in the Send view, the user picks a paired device and sends it, and Cancel sends nothing.

**Architecture:** The Kotlin plugin keeps one pending shared text from the launch intent or `onNewIntent`; a `take_shared` command returns it and clears it; the UI's existing 2 s `refresh` pulls it and shows it with a Cancel button.

**Tech Stack:** Kotlin (Tauri Android plugin), Rust (Tauri 2 commands), React/TS (Vitest).

**Spec:** `docs/superpowers/specs/2026-12-07-pv-20-android-share-target-design.md`

## Global Constraints

- No comments in code or config (AGENTS.md); tool directives only.
- Shared text never logged, in Kotlin or Rust.
- Shared text above 64 KiB (`MAX_TEXT_BYTES`) is refused with `text exceeds 64 KiB`.
- No send without the user pressing Send.
- Coverage ≥ 95 % for `src-app` (`pnpm test`) and `src-core` (`cargo cov`).
- No commits before phase 7. BASE = `5d42def`.

## Review Focus

- A blank share (`EXTRA_TEXT` only whitespace) is ignored, not shown as an empty share. Task 1 test `blank_text_is_ignored`.
- A share of a non-text type (`image/png`) is ignored. Task 1 test `non_text_type_is_ignored`.
- The same share delivered twice (activity recreated) shows once. Covered by clearing in `takeShared`; emulator check in Task 4 (rotate after share).
- A share arriving while the user has typed text replaces it (design call); Task 3 test `shared_text_replaces_typed_text`.
- A `take_shared` failure never breaks the poll or shows an error. Task 3 test `take_shared_failure_is_silent`.

---

### Task 1: Kotlin share intake

**Files:**

- Create: `src-core/gen/android/app/src/main/java/com/pastevia/app/SharedText.kt`
- Modify: `src-core/gen/android/app/src/main/java/com/pastevia/app/PasteviaPlugin.kt`
- Modify: `src-core/gen/android/app/src/main/AndroidManifest.xml`
- Test: `src-core/gen/android/app/src/androidTest/java/com/pastevia/app/SharedTextTest.kt`

**Interfaces:**

- Produces: `object SharedText { fun from(intent: Intent?): String? }`; plugin command `takeShared` resolving `{ "text": String | null }`.

- [ ] **Step 1: Write the failing instrumented tests** in `SharedTextTest.kt`:

```text
plain_text_share_is_read            Intent(ACTION_SEND).setType("text/plain").putExtra(EXTRA_TEXT, "https://example.com/ทดสอบ") -> "https://example.com/ทดสอบ"
blank_text_is_ignored               EXTRA_TEXT "  \n" -> null
missing_text_is_ignored             ACTION_SEND text/plain, no extra -> null
non_text_type_is_ignored            type "image/png" with EXTRA_TEXT "x" -> null
other_action_is_ignored             ACTION_VIEW text/plain EXTRA_TEXT "x" -> null
null_intent_is_ignored              from(null) -> null
```

- [ ] **Step 2: Run them, expect a compile failure** (`SharedText` undefined): `cd src-core/gen/android; ./gradlew.bat connectedX86_64DebugAndroidTest` with the emulator running.

- [ ] **Step 3: Implement `SharedText.from`**: `ACTION_SEND`, `type?.startsWith("text/") == true`, `getCharSequenceExtra(EXTRA_TEXT)?.toString()` non-blank.

- [ ] **Step 4: Plugin.** In `PasteviaPlugin` add `@Volatile private var pending: String? = null`; override `load(webView)` to set `pending = SharedText.from(activity.intent)` and then `activity.intent = Intent()`; override `onNewIntent(intent)` to set `pending` when `SharedText.from(intent)` is non-null; add `@Command fun takeShared(invoke)` resolving `JSObject().put("text", pending)` then clearing it. No logging.

- [ ] **Step 5: Manifest.** Add to `.MainActivity` an `intent-filter` with action `android.intent.action.SEND`, category `android.intent.category.DEFAULT`, data `android:mimeType="text/*"`.

- [ ] **Step 6: Run the instrumented suite, expect all pass** (6 old + 6 new = 12).

### Task 2: Rust `take_shared` command

**Files:**

- Modify: `src-core/src/commands.rs` (new fn + tests)
- Modify: `src-core/src/lib.rs` (command, registration)
- Modify: `src-core/build.rs`, `src-core/capabilities/default.json`

**Interfaces:**

- Consumes: `clipboard::text_reply(serde_json::Value) -> Result<String, ClipboardError>`.
- Produces: `pub fn shared_from(reply: serde_json::Value) -> Result<String, String>` in `commands.rs`; Tauri command `take_shared() -> Result<String, String>` (desktop: `Ok(String::new())`).

- [ ] **Step 1: Write failing test `shared_reply_is_parsed_and_bounded`** in `commands.rs` tests:

```text
shared_from(json!({}))                          == Ok("")
shared_from(json!({"text": null}))              == Ok("")
shared_from(json!({"text": "ก\r\n😀"}))         == Ok("ก\r\n😀")
shared_from(json!({"text": 5}))                 is Err
shared_from(json!({"text": "a".repeat(MAX_TEXT_BYTES)}))      == Ok(..)
shared_from(json!({"text": "a".repeat(MAX_TEXT_BYTES + 1)}))  == Err("text exceeds 64 KiB")
```

- [ ] **Step 2: Run** `cargo test shared_reply_is_parsed_and_bounded` in `src-core`; expect a compile error (no `shared_from`).

- [ ] **Step 3: Implement `shared_from`**: `ClipboardError::Empty` maps to `Ok(String::new())`, other errors to `Err(e.to_string())`, length over `MAX_TEXT_BYTES` to `Err("text exceeds 64 KiB")`.

- [ ] **Step 4: Command in `lib.rs`.** Android: `async fn take_shared(app)` runs `run_mobile_plugin::<serde_json::Value>("takeShared", ())` on the `Bridge`, maps an invoke error to `"share unavailable"`, then `commands::shared_from`. Desktop: `fn take_shared() -> Result<String, String>` returning `Ok(String::new())`. Register in `generate_handler!`; add `"take_shared"` to `build.rs` and `"allow-take-shared"` to `capabilities/default.json`.

- [ ] **Step 5: Run** `cargo test` (all pass), `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`.

### Task 3: UI share flow

**Files:**

- Modify: `src-app/App.tsx`, `src-app/i18n.ts`
- Test: `src-app/App.test.tsx`

**Interfaces:**

- Consumes: `invoke<string>("take_shared")`.
- Produces: message keys `shared` ("ได้รับข้อความที่แชร์ เลือกอุปกรณ์" / "Shared text received — choose a device"), `shareCancelled` ("ยกเลิกการแชร์แล้ว" / "Share cancelled"), `cancelShare` ("ยกเลิก" / "Cancel").

- [ ] **Step 1: Write failing tests** (default handler `take_shared: () => ""` in `beforeEach`):

```text
shared_text_fills_the_send_view       take_shared returns "https://example.com" once; from the Devices view, after render the textarea holds it, the Send view shows, status "ได้รับข้อความที่แชร์ เลือกอุปกรณ์"
cancel_clears_share_and_sends_nothing share then click "ยกเลิก": textarea empty, status "ยกเลิกการแชร์แล้ว", no send_text call
send_after_share_sends_once           share, paired online device, click send: send_text called once with the shared text; Cancel button gone
shared_text_replaces_typed_text       type "old", then share "new": textarea "new"
take_shared_failure_is_silent         take_shared rejects: no role=alert, devices still listed
```

- [ ] **Step 2: Run** `pnpm test`; expect the new tests to fail.

- [ ] **Step 3: Implement.** In `refresh`, also `invoke<string>("take_shared")`; on a non-empty result `setText`, `setView("send")`, `setShared(true)`, `setError(null)`, `setStatus("shared")`; ignore rejection. A Cancel button (outline) next to Copy, shown while `shared`, sets text `""`, `shared` false, status `shareCancelled`. A successful `send` clears `shared`.

- [ ] **Step 4: Run** `pnpm test` (all pass, coverage ≥ 95 %) and `pnpm lint`.

### Task 4: Emulator check and record

**Files:**

- Create: `docs/verification/PV-20.md`

- [ ] **Step 1:** `pnpm build`, then build the x86_64 debug APK (`pnpm tauri android build --debug --target x86_64 --apk`), install on `Galaxy_Tab_A11`.
- [ ] **Step 2:** Pair state from PV-19 must still hold; desktop app running (`pnpm tauri dev`).
- [ ] **Step 3:** Browser share: open a page in the emulator browser, Share → Pastevia, pick the PC, Send; set PC clipboard to `SENTINEL` first, then Copy on the PC side and compare with `Get-Clipboard -Raw`.
- [ ] **Step 4:** Cancel: share again, press Cancel; PC incoming list unchanged.
- [ ] **Step 5:** Share while the app is running (onNewIntent) and rotate after a share (no second share shown).
- [ ] **Step 6:** Write `docs/verification/PV-20.md` with real results, gate output, and limits (no physical device). Format with `pnpm exec biome format --write`, diff, `pnpm lint`.
