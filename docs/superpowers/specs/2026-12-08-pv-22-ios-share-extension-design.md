# PV-22 iOS Share Extension & Pairing — Design

## Intent

Let an iPhone user share text or a link from another app (Safari, Notes, any app with a share sheet) to Pastevia, then open Pastevia, pick a paired computer and press Send (FR-08). This is the iOS counterpart of the Android share target (PV-20). The ticket also asks for an App Group only as far as needed, and a proposal for QR pairing.

Acceptance criteria (Notion PV-22):

- The share sheet sends only after the user confirms.
- No promise of background sync.
- Real test results and limitations recorded.

## Goals

- A share extension `Pastevia` appears in the iOS share sheet for plain text and for one web URL.
- The extension stores the shared text in the App Group `group.com.pastevia.app` and tells the user to open Pastevia. It sends nothing.
- When Pastevia is open, the existing 2 s `refresh` in the UI calls `take_shared`; on iOS this now reads and removes the stored text through the Swift plugin. The UI then behaves exactly as on Android: the Send view opens with the text, the status "Shared text received — choose a device" and a Cancel button. Nothing is sent until the user presses Send on a device.
- An ADR with status Proposed for QR pairing. No QR code is built.
- `docs/verification/PV-22.md` with the actual device results and limitations.

## Non-goals

- QR pairing code, a camera permission or a scanner.
- Opening Pastevia from the extension. iOS gives share extensions no supported way to open their containing app; the user opens it.
- Sending from inside the extension. The extension cannot run the Rust core, the TLS link or the Keychain identity.
- Images, files, several URLs, or rich text.
- Any UI change in the web view.
- Background sync, background receive or notifications.

## Anti-goals

- Text sent without a press on Send in Pastevia.
- Shared text in any log, `print`, `NSLog`, error string or rejection message.
- Shared text kept after Pastevia has taken it: `takeShared` removes it in the same call that reads it.
- Claiming the device criterion from a simulator or from CI. If the owner's iPhone run is not done, or the App Group does not work under Sideloadly, the criterion is **not verified** and the ticket does not go to Done.

## Constraints

- AGENTS.md: no comments in code or config (Swift, plist, YAML, entitlements), mocks for system and network in unit tests, coverage ≥ 95 % for `src-app` and `src-core`, no claim that iOS was tested on Windows.
- No Mac. Every iOS build runs on the GitHub Actions `macos-latest` runner; the owner installs the unsigned `.ipa` with Sideloadly and a free Apple ID (PV-21).
- Free Apple ID: the extension is a second App ID (10 per 7 days); the app expires after 7 days. Whether Sideloadly registers the App Group for a free account and keeps the extension is **unknown** until the device run.
- CI builds with `CODE_SIGNING_ALLOWED: NO`. An unsigned binary carries no entitlements, so a re-signer has no App Group to keep. The CI build must embed the entitlements in both binaries (for example ad-hoc signing with `CODE_SIGN_IDENTITY=-`), and CI must check them with `codesign -d --entitlements`.
- The 64 KiB limit stays in Rust: `commands::shared_from` refuses longer text with `text exceeds 64 KiB`, and the UI shows "Text is longer than 64 KiB" (PV-20). The extension does not duplicate it.
- `pastevia.xcodeproj/project.pbxproj` is ignored by git; `project.yml` is the source and CI runs `xcodegen generate`.

## Approaches

### Handing the text from the extension to the app

| Option                                     | Trade-off                                                                                                        | Picked  |
| ------------------------------------------ | ---------------------------------------------------------------------------------------------------------------- | ------- |
| A. App Group `UserDefaults`                | Apple's documented way; needs the App Group entitlement, which Sideloadly with a free Apple ID may not provision | **Yes** |
| B. Named `UIPasteboard` shared by the team | No entitlement; not documented for extension hand-off, text sits in pasteboard storage, may trigger paste prompt | No      |
| C. A with B as fallback                    | Covers a Sideloadly failure; twice the code and two paths to test on a device                                    | No      |

The owner picked A (this session).

### What the extension shows

| Option                                                   | Trade-off                                                                             | Picked  |
| -------------------------------------------------------- | ------------------------------------------------------------------------------------- | ------- |
| 1. One alert: "Saved — open Pastevia to choose a device" | Least code; the real confirmation is the Send press in Pastevia, as on Android        | **Yes** |
| 2. `SLComposeServiceViewController` with a Post button   | Built-in sheet; "Post" suggests the text is sent at that moment, which it is not      | No      |
| 3. A custom view with a device picker                    | Needs the paired list in the App Group and still cannot send; duplicates the app's UI | No      |

## Design

### Share extension target

- New target `pastevia_share` in `src-core/gen/apple/project.yml`: `type: app-extension`, `platform: iOS`, bundle id `com.pastevia.app.share`, sources in `src-core/gen/apple/pastevia_share/`, its own `Info.plist` and entitlements. The app target embeds it (`dependencies: - target: pastevia_share`).
- `Info.plist` `NSExtension`: point `com.apple.share-services`, principal class `$(PRODUCT_MODULE_NAME).ShareViewController`, activation rule `NSExtensionActivationSupportsText = true` and `NSExtensionActivationSupportsWebURLWithMaxCount = 1`.
- `ShareViewController` (a plain `UIViewController`):
  1. Loads the first attachment that conforms to `public.url` (its `absoluteString`) and the first that conforms to `public.plain-text`.
  2. Picks the text with a pure function: the URL if present, else the plain text; blank or missing gives nothing. A `file:` URL is skipped, and a plain text that contains the URL wins over the URL alone (minor fixes after the final review).
  3. With a text: writes it with the current time in seconds since 1970 as JSON to `shared.json` in the App Group container, with an atomic write that replaces any earlier share, and shows an alert with OK; OK completes the request. Without a text, without a container, or when the write fails: an alert saying nothing could be shared, and OK cancels the request. The file replaced `UserDefaults` after the final review, because reading and then removing two keys could drop a share written in between.
- Alert wording is Thai when the first preferred language starts with `th`, else English. The wording choice is a pure function too.

### App side

- The app target gets the same App Group entitlement.
- Swift plugin `takeShared`: renames `shared.json` to a unique name in the same container (one atomic step, so a share written later stays for the next take), reads and deletes the renamed file, and resolves `{ "text": … }` only when the text is fresh; otherwise it resolves `{}`. Fresh means a pure function returns true: a text is present, `sharedAt` is present, and the age `now - sharedAt` is between 0 and 600 seconds inclusive. A negative age (clock moved back) or a missing `sharedAt` counts as stale. A stale text is removed and never returned. When the app has no container for the group (`FileManager.containerURL(forSecurityApplicationGroupIdentifier:)` is `nil`, so the entitlement is missing), it rejects with the fixed label `unavailable`; the extension makes the same check and then shows the "nothing to share" alert instead of claiming it saved (final review fix).
- Rust: `take_shared` with the plugin call is compiled for `cfg(mobile)` instead of Android only; the empty stub becomes `cfg(desktop)`. `commands::shared_from` is reused unchanged. A plugin error becomes `share unavailable`, which the UI already ignores.

### Tests

- Swift self-checks compiled with `swiftc` in CI like `PasteReplyCheck.swift`: for the extension, URL wins over text, plain text alone, Thai, emoji, multi-line, blank and missing give nothing, Thai and English alert wording; for the plugin, age 0 and 600 are fresh, 601, negative and missing `sharedAt` are stale, missing text gives nothing.
- CI: after the unsigned build, check that both the app and the extension inside `Pastevia.app` carry `com.apple.security.application-groups` with `group.com.pastevia.app`, and that `PlugIns/` holds the extension.
- CI also uploads a fallback artifact `pastevia-ios-ipa-noshare`: the same app with `PlugIns/` removed and no entitlements, checked to carry no `com.apple.security.application-groups`. If Sideloadly cannot install the App Group build, the owner installs this one and keeps the PV-21 features; `takeShared` then rejects with `unavailable`, which the UI ignores.
- Rust and UI: no new logic beyond a `cfg` change; existing `shared_from` and UI share tests cover the path.

### QR pairing proposal

`docs/adr/0002-qr-pairing.md`, status Proposed. It describes, without building:

- The waiting device shows a QR code carrying its LAN address and pairing port, so the iPhone, which has no mDNS (PV-21), does not need the address typed.
- The QR code adds no trust: the commit-then-reveal code comparison of PV-09 stays, so a swapped or photographed QR code cannot pair without the user's confirmation on both devices.
- What it would need on iOS: camera permission and a scanner, and what that costs a free-Apple-ID install.
- Open questions for the owner before it becomes a ticket.

### End-to-end run on the iPhone

1. CI builds the `.ipa`; the owner installs it with Sideloadly. Record whether Sideloadly keeps the extension and the App Group, and what it says.
2. The iPhone and the Windows desktop app are already paired (PV-21), with the PC's address entered.
3. Safari → Share → Pastevia: the alert shows. The PC Received list does not change.
4. Open Pastevia: the Send view shows the URL with Cancel. Send to the PC; copy on the PC and compare.
5. Share from Notes: Thai, multi-line text. Same check.
6. Share, open Pastevia, press Cancel: the PC Received list does not change, and the text does not come back on the next refresh.
7. Share, then open Pastevia after more than 10 minutes: no text arrives and the Send view does not open.
8. If the App Group build does not install: install `pastevia-ios-ipa-noshare`, check that PV-21 send and receive still work, and record the Sideloadly message.

The agent cannot drive the iPhone. The owner runs the device steps; `PV-22.md` says so.

## Calls made by the designer (owner to check)

- The extension sends nothing; the confirmation is the Send press in Pastevia, as PV-20 did on Android.
- One pending share; a new share replaces the old one.
- A shared text waits in the App Group file `shared.json` on disk for at most 10 minutes of use: Pastevia drops an older one when it next takes it (owner decision, this session). The file still holds the text until Pastevia runs `takeShared`; that is recorded as a limitation.
- CI builds a fallback `.ipa` without the extension and App Group (owner decision, this session).
- The App Group name `group.com.pastevia.app` is fixed in code. Code cannot learn a renamed group, but it can tell that the fixed one is missing (`containerURL` is `nil`) and then says so. If Sideloadly rewrites the group name, the result is recorded and the device criterion is **not verified**.
- No 64 KiB check in the extension; Rust refuses longer text when the app takes it.
- QR pairing is a proposal document only.
- If the App Group does not work under Sideloadly, PV-22 is merged with the device criterion **not verified**, the Sideloadly result is recorded, and the Notion ticket goes to In Progress.

## Left to the builder

- How the entitlements get embedded in the unsigned CI build (ad-hoc signing or another way), as long as the CI check above passes.
- How `ShareViewController` loads attachments (`loadItem` or `loadObject`), as long as it runs on the main thread when it shows the alert.
- Exact wording of the two alerts.
- How the gates are recorded in `PV-22.md`, following `PV-20.md` and `PV-21.md`.
