# PV-21 iOS Manual Clipboard — Design

## Intent

Make Pastevia build and run on iOS so that an iPhone can pair with the Windows desktop and send and receive text by hand, end to end, through the real app (FR-08). The iPhone touches the clipboard only when the user presses a button with the app in the foreground. The ticket asks for a Swift adapter, user-initiated paste and copy, a fallback when the user denies clipboard access, a run on a real iOS device, and the real results and limitations recorded.

The owner has an iPhone but no Mac. Every iOS build runs on a GitHub Actions `macos-latest` runner. The owner installs the build on the iPhone from Windows with Sideloadly and a free Apple ID (owner decision, this session).

## Goals

- A GitHub Actions workflow builds the iOS app on `macos-latest` and uploads an unsigned `.ipa` as an artifact. Sideloadly on the owner's Windows PC signs it with the owner's free Apple ID and installs it on the iPhone.
- One Swift Tauri plugin inside the app's own iOS project, registered from Rust with `register_ios_plugin`, with the same clipboard commands the Android plugin has: `readText` and `writeText(text)`, both on `UIPasteboard.general`.
- Paste denial fallback: when the user taps "Don't Allow Paste", `readText` rejects with the fixed label `denied`. The UI shows a localized message that tells the user to paste by hand into the Send text field, and moves focus there. Sending typed or hand-pasted text works as it does today.
- The device identity is kept in the iOS Keychain through the existing `keystore::keychain::KeychainStore`, compiled for iOS as well as macOS.
- Desktop-only pieces stay desktop-only, as on Android: tray, single instance, `arboard`, the clipboard watcher, close to tray. Auto sync refuses on iOS as on Android.
- An end-to-end run between the iPhone and the Windows desktop app on the same Wi-Fi network: pair, send iPhone → PC, send PC → iPhone, copy on both sides, Thai, multi-line and URL text intact, and the denial fallback exercised once.
- `docs/verification/PV-21.md` with the actual results and limitations.

## Non-goals

- A Mac, Xcode on the owner's machine, an Apple Developer Program membership, TestFlight or App Store packaging.
- mDNS on iOS. It needs Apple's multicast entitlement, which a free Apple ID cannot get. The iPhone reaches the PC, and the PC reaches the iPhone, through manually entered addresses (PV-19).
- The iOS share sheet (a share extension), auto sync, background receive, notifications, widgets.
- iPad layout work beyond what the existing web view gives.
- Persisting manual addresses across restarts (unchanged from PV-19).

## Anti-goals

- Reading the clipboard without a user action. No watcher, no read on launch or on return to the foreground.
- Claiming the iOS device criterion from a simulator run. Simulator results are reported as simulator results. If the device run is not done, the criterion is reported as **not verified** and the Notion ticket does not go to Done.
- Clipboard content in any log, error string, Swift `print`/`NSLog` call or rejection message.
- Text delivered to any device other than the pinned peer the user picked (unchanged: `sync::send_to` checks the fingerprint before any text is sent).
- The agent entering the owner's Apple ID or password anywhere. The owner types them into Sideloadly.

## Constraints

- AGENTS.md: no comments in code or config (Swift, plist, YAML and Xcode project files included, except tool-required directives), native APIs behind traits, mocks for system and network in unit tests, coverage ≥ 95 % for `src-app` and `src-core`, no claim that iOS was tested on Windows.
- iOS-only Rust code is excluded from `cargo cov` like the Android adapters; logic that can be pure lives in shared, tested files.
- `tauri ios init` and every Xcode step run only on macOS, so only in CI. The generated `src-core/gen/apple` project is committed, as `gen/android` is.
- The owner's iPhone runs iOS 27.2.1, so the paste prompt ("Don't Allow Paste") and Developer Mode both exist on the test device. The app keeps Tauri's default minimum iOS version.
- Free Apple ID limits: the installed app expires after 7 days, three sideloaded apps at most, Developer Mode must be on (iOS 16+). The iPhone trusts the developer certificate in Settings after the first install.
- GitHub macOS runners sometimes get no capacity (PV-16 runs 2, 4–6). The workflow has a time limit and the results record each run as it happened.
- Fixed ports stay: sync `47321`, pairing `47322`.

## Approaches

### Getting the app onto the iPhone without a Mac

| Option                                                        | Trade-off                                                                                     | Picked  |
| ------------------------------------------------------------- | --------------------------------------------------------------------------------------------- | ------- |
| A. CI builds an unsigned `.ipa`; owner sideloads (Sideloadly) | Free; app expires in 7 days; a third-party tool receives the owner's Apple ID credentials     | **Yes** |
| B. Paid Developer Program, CI signs, TestFlight               | No third-party tool gets the Apple ID; 90-day builds; costs money and App Store Connect setup | No      |
| C. Simulator only in CI                                       | Free and simple; cannot meet "tested on real iOS"                                             | No      |

### Swift adapter shape

| Option                                                                   | Trade-off                                                                                       | Picked  |
| ------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------- | ------- |
| 1. Swift plugin for the clipboard; Keychain through Rust `KeychainStore` | Reuses tested macOS code; Swift covers only what Rust cannot reach well (`UIPasteboard` prompt) | **Yes** |
| 2. Swift plugin for clipboard and Keychain, mirroring Android exactly    | Symmetric with Android; more Swift to own and test, duplicates working Rust code                | No      |

## Design

### iOS build (CI)

- New workflow `.github/workflows/ios.yml` on `macos-latest`, triggered like `macos.yml` (paths and `workflow_dispatch`).
- Steps: install, `cargo clippy --target aarch64-apple-ios -- -D warnings` (iOS-only Rust code is not compiled by the desktop gates), Swift tests on an iOS simulator, `.ipa` build with code signing off, upload the `.ipa` as artifact `pastevia-ios-ipa`.
- `tauri ios init` is run once in CI (a `workflow_dispatch` input or a separate job) and its output is downloaded and committed as `src-core/gen/apple`. After that the workflow builds from the committed project.
- `Info.plist` carries `NSLocalNetworkUsageDescription` (iOS asks for local network access on the first LAN connection). No `NSBonjourServices`.

### Swift plugin

- Class `PasteviaPlugin` in the iOS project, registered from Rust with `register_ios_plugin`.
- `readText`: if `UIPasteboard.general.hasStrings` is false → reply with no text (Rust maps it to "clipboard has no text"); if it is true and `string` is nil → reject with `denied`; otherwise reply with the text. `hasStrings` does not trigger the paste prompt; reading `string` does.
- `writeText(text)`: sets `UIPasteboard.general.string`.
- Any other failure rejects with a fixed label, never with the error text.
- The decision from `hasStrings` and `string` lives in one pure Swift function with XCTest cases on the simulator: no strings, denied, Thai, emoji, multi-line.

### Rust side

- The plugin handle (`Bridge`) and the clipboard adapter are shared by Android and iOS (`cfg(mobile)`). The adapter calls the same `readText`/`writeText` commands on both.
- `clipboard_error` gains the label `denied` → `ClipboardError::Unavailable("denied")`, with a unit test.
- `load_trust` uses `KeychainStore` on iOS (`cfg(any(target_os = "macos", target_os = "ios"))`); `security-framework` is added for iOS.
- `take_shared` returns an empty string on iOS, as on desktop.
- mDNS is not started on iOS: the mDNS daemon is compiled out for `target_os = "ios"`, the discovery list holds manual entries only, and the local network prompt comes on the first pairing connection, not at launch.
- `cargo cov` ignores the iOS-only file(s), like `clipboard.android.rs`.

### UI

- When `read_clipboard` fails with "clipboard unavailable: denied", the Send view shows a localized message (Thai and English) saying iOS did not allow paste and the user can paste into the field by hand, and focuses the Send text field. A unit test covers it.
- No other UI change.

### End-to-end run on the iPhone

1. CI produces the `.ipa`; the owner downloads it and installs it with Sideloadly. The owner enables Developer Mode and trusts the certificate.
2. PC: the installed Windows release build, waiting for pairing.
3. iPhone: adds the PC's LAN address, pairs, both sides confirm. iOS asks for local network access; the owner allows it.
4. PC adds the iPhone's LAN address manually.
5. iPhone → PC and PC → iPhone: Thai, multi-line and URL text, five samples each way; copy on the receiving side and check the result.
6. Denial: on the iPhone, press paste, tap "Don't Allow Paste", check the fallback message and focus, paste by hand, send, check on the PC.
7. Background: with the app in the background, nothing is read. Receiving stops while iOS suspends the app; recorded as a limitation.

The agent cannot drive the iPhone. The owner performs the iPhone steps and reports what each shows; `PV-21.md` records that the device steps were run by the owner.

## Calls made by the designer (owner to check)

- Keychain from Rust, not Swift (approach 1): the ticket's "Swift adapter" is met by the clipboard plugin.
- Receiving on the iPhone works only while the app is in the foreground. No background mode is requested.
- The default device name stays "Pastevia" and the default language stays English on iOS, as on Android; both can be changed in settings.
- The 7-day expiry of a free-account install is a limitation, not a defect.
- No receiver restart on return to the foreground is built up front. Step 5 checks PC → iPhone after the owner has switched to iOS Settings to read the iPhone's address. If receiving is dead after that, it is fixed in this task as a bug (restart the receiver when the app resumes), with a test.
- Reinstalling with Sideloadly under the same Apple ID keeps the bundle id and team, so the Keychain identity should survive the 7-day reinstall. The run checks this once if a reinstall happens; if the identity is lost, re-pairing is recorded as a limitation.
- The branch stays unmerged until the owner's device run. If the owner cannot run it, the branch is merged with the device criterion reported as **not verified** and the Notion ticket goes to In Progress, as PV-20 did.

## Left to the builder

- How the Swift plugin is linked into the app target (Swift in `gen/apple` with the `ios_plugin_binding!` symbol, or a local Swift package), whichever builds in CI.
- How the `.ipa` is produced without signing (`tauri ios build` options or `xcodebuild archive` with `CODE_SIGNING_ALLOWED=NO`, then zipping `Payload/`).
- How `gen/apple` is brought from CI into the repo.
- Exact wording of the new UI strings.
- How the gates are recorded in `PV-21.md`, following `PV-19.md` and `PV-20.md`.
