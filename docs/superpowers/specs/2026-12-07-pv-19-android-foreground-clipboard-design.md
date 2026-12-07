# PV-19 Android Foreground Clipboard — Design

## Intent

Make Pastevia build and run on Android so that a phone can pair with a desktop and send and receive text by hand, end to end, through the real app (FR-08). The phone touches the clipboard only when the user presses a button with the app in the foreground. The ticket asks for a Kotlin adapter, explicit paste/send/copy, a run on a physical Android device, no background clipboard read without permission, and the real results and limitations recorded.

## Goals

- `pnpm tauri android build` produces a debug APK for `x86_64` that installs and starts on the owner's emulator (`Galaxy_Tab_A11`, Android 15 x86_64).
- One Kotlin Tauri plugin, inside the app's own Android project, with two parts:
  - clipboard: read and write `text/plain` through `ClipboardManager`,
  - secret store: one AES-256-GCM key in the Android Keystore (`AndroidKeyStore`, non-exportable) that encrypts the identity blob, stored as a file in the app's private `filesDir`.
- Rust adapters on Android that implement the existing `Clipboard` and `SecretStore` traits by calling that plugin, so `load_trust`, `read_clipboard`, `write_clipboard` and the receiver work unchanged above the trait.
- Desktop-only pieces stay desktop-only: tray, `tauri-plugin-single-instance`, `arboard`, the clipboard watcher, close-to-tray.
- **Scope change (owner decision, this session):** a paired device can be reached through a manually entered address, not only through mDNS. This reverses the PV-11 decision "No sending to devices reachable only through a manually entered IP" and is recorded as a scope change in `PV-19.md`.
- An end-to-end run on the emulator with the Windows desktop app: pair, send emulator → PC, send PC → emulator, copy on both sides, Thai and multi-line text intact.
- `docs/verification/PV-19.md` with the actual results and limitations.

## Non-goals

- iOS (PV-21), the Android share menu (share intent), auto sync on Android, background service, notifications.
- mDNS on a physical phone (`WifiManager.MulticastLock`); the emulator cannot see mDNS through its NAT anyway.
- Release signing, Play Store packaging, ARM APKs, Android CI.
- Persisting manual addresses across restarts (the manual list is in memory today, and stays so).
- Auto sync to manually reached devices (auto sync keeps sending to mDNS devices only).

## Anti-goals

- Reading the clipboard without a user action. Android 10+ already refuses background reads; the app must not try (no watcher, auto sync refuses on Android as it does today on unsupported platforms).
- Storing the identity key in plain form anywhere, including app-private storage.
- Text delivered to any device other than the pinned peer the user picked. A wrong manual address must fail before any text is sent.
- Claiming the physical-device criterion from an emulator run. That criterion is reported as **not verified**, and the Notion ticket does not go to Done.
- Clipboard content in any log, error string, Kotlin `Log` call or exception message.

## Constraints

- AGENTS.md: no comments in code or config (Kotlin and Gradle files included), traits for native APIs, mocks for system and network in unit tests, coverage ≥ 95 % for `src-app` and `src-core`.
- Android-only Rust files are excluded from `cargo cov` like `credential.rs`, `keychain.rs`, `win32.rs`; logic that can be pure lives in shared, tested files.
- Toolchain already on this machine (checked 2026-12-07): Rust Android targets, NDK 30.0.16248370, `JAVA_HOME` (Android Studio JBR), `NDK_HOME`, emulator boots with WHPX. `tauri android init` has not been run yet.
- Fixed ports stay: sync `47321`, pairing `47322`.
- Emulator networking is NAT: the emulator reaches the host at `10.0.2.2`; the host reaches the emulator only through `adb forward`. Pairing only dials the fixed pairing port, so pairing is started from the emulator (`pairing_connect` to `10.0.2.2`, PC waits).

## Approaches

### Kotlin adapter

| Option                                                                      | Trade-off                                                                   | Picked  |
| --------------------------------------------------------------------------- | --------------------------------------------------------------------------- | ------- |
| A. One in-app Kotlin plugin for clipboard and Keystore                      | Matches "Kotlin adapter"; no new dependency; ~100 lines of Kotlin to own    | **Yes** |
| B. `tauri-plugin-clipboard-manager` for clipboard + own Kotlin for Keystore | Less clipboard code; two mechanisms and a new dependency; Kotlin still owed | No      |
| C. JNI from Rust (`jni` crate)                                              | No Kotlin; contradicts the ticket, `unsafe` JNI, hard to test               | No      |

### Reaching a device without mDNS

| Option                                                              | Trade-off                                                                                             | Picked  |
| ------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------- | ------- |
| 1. Send to a paired device through manual addresses                 | Real end-to-end on the emulator; also helps WSL and multicast-blocked networks; reverses a PV-11 rule | **Yes** |
| 2. Keep mDNS-only; prove the network path with a PV-18-style binary | Smaller; the app itself never sends or receives on the emulator                                       | No      |

## Design

### Android build

- `tauri android init` creates `src-core/gen/android`; it is committed.
- `Cargo.toml`: `tray-icon`, `tauri-plugin-single-instance` and `arboard` move under desktop-only targets; Android builds without them.
- `lib.rs`: tray, single-instance, close-to-tray and the watcher are compiled for desktop only (`#[cfg(desktop)]` or the existing OS list). Everything else in `setup` runs on Android.
- `tauri.conf.json` and capabilities: the main window and the existing command allow-list apply on Android; no new command is exposed to the web view.

### Kotlin plugin

- Class `PasteviaPlugin` in the app package `com.pastevia.app`, registered from Rust with `register_android_plugin`.
- Commands: `readText`, `writeText(text)`, `loadSecret`, `saveSecret(secret)`. The secret crosses the bridge as base64.
- `readText` returns an "empty" result when there is no text; any other failure returns a fixed error label, never the exception text.
- Keystore: key alias fixed, AES/GCM/NoPadding, 256-bit, random 12-byte IV stored in front of the ciphertext, file in `filesDir`. A file that fails to decrypt is reported as corrupt, not replaced.
- Instrumented tests (`connectedDebugAndroidTest`) on the emulator: clipboard round trip with Thai, emoji and multi-line text; secret save/load round trip; the stored file is not the plain secret; a tampered file is refused.

### Rust adapters (Android only)

- `clipboard::android::AndroidClipboard` implements `Clipboard`; `keystore::android::AndroidStore` implements `SecretStore`. Both hold the plugin handle.
- The plugin handle is stored in app state at setup; `read_clipboard`, `write_clipboard` and `load_trust` pick the Android adapter on Android and the current adapters elsewhere.
- Mapping from plugin results to `ClipboardError` and `StoreError` lives in a shared, tested function (fixed labels only).

### Manual addresses for paired devices (shared code, all platforms)

- `send_target`: when the paired device has no mDNS address, it returns the manual addresses in the discovery list as candidates.
- `send_text` tries the candidates in order with the existing `sync::send_to`. `send_to` already checks the peer fingerprint against the chosen device before sending any text, so a wrong address fails with no text sent. The first address that succeeds is remembered in memory for that device id and tried first next time.
- No candidates → `"device offline"`, as today.
- UI: a paired device counts as reachable when it has an mDNS entry **or** any manual entry exists; the send button follows that. The online/offline label stays mDNS-based and a third label shows "via manual address". Thai and English strings are added.

### End-to-end run on the emulator

1. PC: Windows dev or release build, waits for pairing. Firewall: the installed release build already has the PV-15 rule; a dev build may need the owner to allow it.
2. Emulator: adds `10.0.2.2`, pairs with the PC, both sides confirm.
3. Host: `adb forward tcp:47331 tcp:47321`; PC adds `127.0.0.1:47331`.
4. Emulator → PC and PC → emulator: send Thai, multi-line and URL text; copy on the receiving side; read it back from the clipboard. Five samples each way.
5. Background check: with the app in the background, nothing reads the clipboard (no watcher on Android; auto sync toggle returns the unsupported error).

## Calls made by the designer (owner to check)

- Android Auto Backup is off (`android:allowBackup="false"`): the Keystore key is never backed up, so a restored identity file could never be decrypted, and the paired-device list should not leave the phone either. Recovery from a corrupt identity is the system "Clear storage" action, the Android counterpart of deleting the desktop credential; no reset button is added. Recorded as a limitation.
- Default device name stays "Pastevia" and the default language stays English on Android (`computer_name` and `Lang::system` have no Android branch); the user can change both in settings. No extra plugin command. Recorded as a limitation.
- `read_clipboard` and `write_clipboard` become async commands so the plugin call does not block the main thread.
- The plugin's own commands are not callable from the web view: no capability grants them, and a test checks the capability file lists no `plugin` permission for them.
- Trying manual addresses is capped: each attempt uses the existing dial timeout, and the whole send gives up after 10 s with `"device offline"`.
- `cargo clippy --target x86_64-linux-android -- -D warnings` is an extra gate, because Android-only code is not compiled by the desktop gates.

## Left to the builder

- Exact file layout of the Kotlin plugin inside `gen/android` and the Gradle test setup.
- How the plugin handle reaches the commands (managed state or a lazy getter).
- The exact wording of the new UI strings.
- How the gates are recorded in `PV-19.md`, following `PV-18.md`.
