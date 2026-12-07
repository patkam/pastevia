# PV-20 design — Android share target

Date: 2026-12-07. Ticket: PV-20 (FR-08). Depends on PV-19.

## Intent

A user shares text or a URL from another Android app (for example the
browser) to Pastevia, picks a paired (trusted) device and sends it. Cancel
sends nothing.

Acceptance criteria: sending from a browser works; cancel sends no data;
real test results and limits are recorded.

## Goals, non-goals

- Goal: `ACTION_SEND` with a `text/*` type puts the shared text in the Send
  view, ready for the user to pick a paired device.
- Goal: a Cancel control clears the shared text; no `send_text` call happens
  unless the user presses Send.
- Non-goal: sharing files, images or `ACTION_SEND_MULTIPLE`.
- Non-goal: sending automatically on share. The user always picks the device.
- Anti-goal: shared text in a log, or a send the user did not start.

## Approaches

1. **Pull through the existing poll (picked).** Kotlin keeps one pending
   shared text; a `take_shared` command returns it and clears it; the UI's
   existing 2 s `refresh` calls it. Least code, no new event permission.
   Cost: up to 2 s before the text shows.
2. Push an event from the plugin (`trigger`). Instant, but needs a listener
   permission, and a cold start still needs a pull because the web view is
   not listening yet.
3. A separate share activity with its own device picker. Duplicates the
   Send view; rejected.

The owner picked approach 1 with a Cancel button.

## Design

- Manifest: `MainActivity` gets an `intent-filter` for
  `android.intent.action.SEND`, category `DEFAULT`, `mimeType="text/*"`.
  `singleTask` already delivers a share to a running app through
  `onNewIntent`.
- Kotlin `SharedText.from(intent)`: returns the `EXTRA_TEXT` as a string only
  for `ACTION_SEND` with a `text/` type and non-blank text, else `null`.
- `PasteviaPlugin`: reads the launch intent in `load`, then replaces the
  activity's intent with an empty `Intent()` so a recreated activity does
  not deliver the same share twice; `onNewIntent` sets the pending text when
  `SharedText.from` returns one. New command `takeShared` resolves
  `{ text }` with the pending text (or `null`) and clears it.
- Rust: command `take_shared`. On Android it calls `takeShared` and parses
  the reply with the shared `text_reply`; a text above `MAX_TEXT_BYTES`
  (64 KiB) is refused with `text exceeds 64 KiB`, the same label as
  `write_to`. On desktop it returns an empty string. Added to `build.rs` and
  to `capabilities/default.json`.
- UI (`App.tsx`): `refresh` also calls `take_shared`. A non-empty result
  replaces the text box, switches to the Send view, sets a `shared` flag and
  shows the status "Shared text received — choose a device". While `shared`
  is set, a Cancel button shows; it clears the text and the flag and shows
  "Share cancelled". A successful send clears the flag. Thai and English
  strings.

## Builder's calls

- A shared text replaces whatever was in the text box.
- The `EXTRA_SUBJECT` is ignored; browsers put the URL in `EXTRA_TEXT`.
- Pressing Back leaves the app without sending; no extra handling.

## Verification

- Kotlin instrumented test for `SharedText.from` (action, type, blank,
  missing extra).
- Rust unit tests for the reply parsing and the size limit.
- Vitest: a shared text fills the box and switches view; Cancel clears it
  and `send_text` is never called; Send after a share calls `send_text` once.
- Emulator: share a page from the browser to Pastevia, send to the PC, check
  the PC clipboard; share then Cancel and check the PC inbox is unchanged.
  No physical device: that is recorded as not verified.
