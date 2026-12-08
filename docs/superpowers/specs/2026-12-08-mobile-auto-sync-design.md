# Mobile auto sync — Design

Date: 2026-12-08. Source: owner feedback after the PV-22 device run
("no send button, copy and it syncs"). Notion ticket: not yet assigned.
Depends on PV-12 (auto sync), PV-13 (saved settings), PV-21 (iOS clipboard).

## Intent

The owner tests Windows ↔ iPhone. Today Auto Sync does nothing on that pair:

- The PC sends auto-sync text only to peers that mDNS lists
  (`AutoSync::targets` uses `mdns_addr`). The iPhone has no mDNS, so the PC
  never sends it anything.
- On iOS and Android `set_auto_sync(true)` is refused, received text is never
  written to the clipboard (`write_synced` is a no-op on mobile), and nothing
  sends a copy made on the phone.

iOS does not let an app read the clipboard in the background. The closest
behaviour it allows: the phone sends its clipboard when Pastevia comes to the
foreground, and writes received text to its clipboard while it is open.

## Goals

1. Auto-sync sends reach paired peers through manually added addresses as well
   as mDNS, in the same order manual send uses (mDNS, last good, manual).
2. On mobile the Auto Sync switch can be turned on and is saved, as on
   desktop. No watcher runs on mobile.
3. On mobile, with Auto Sync on, text received from a paired, unpaused peer is
   written to the clipboard through the mobile plugin (`writeText`), with the
   same loop rules as desktop (`AutoSync::incoming`).
4. A new command `sync_clipboard_now`: on mobile, with Auto Sync on, it reads
   the clipboard once and queues it for the auto-sync sender if
   `AutoSync::outgoing` accepts it (not empty, not equal to the last synced
   text). With Auto Sync off it does not read the clipboard. On desktop it
   does nothing (the watcher already covers it).
5. The UI calls `sync_clipboard_now` when the app starts and each time the page
   becomes visible, only while Auto Sync is on.
6. After a pairing succeeds and Auto Sync is off, the pairing view offers
   "Turn on Auto Sync" once, on both devices. Turning it on is the user's
   choice (opt-in rule in AGENTS.md).

## Non-goals

- Background clipboard reading or background receive on iOS.
- Avoiding the iOS paste prompt with `UIPasteboard.changeCount` (needs new
  Swift, and iOS CI is blocked by GitHub billing). The owner can choose
  "Allow" under iOS Settings → Pastevia → Paste from Other Apps.
- Persisting received text (separate decision, AGENTS.md change).
- QR pairing (ADR 0002).

## Anti-goals

- Reading the clipboard while Auto Sync is off.
- Clipboard content in any log or error string.
- Sending to a paused or unpaired device.

## Design

- `AutoSync::targets(peers, devices, last_good)` returns
  `(Fingerprint, Vec<SocketAddr>)` per unpaused paired peer, built with
  `commands::send_candidates`; peers with no address are left out.
  `send_auto` tries the addresses with `commands::send_first` and records the
  address that worked in `LastGood`.
- `switch_auto_sync` on mobile: `on` sets `AutoSync` on and saves
  `auto_sync = true`; refused only when trust failed to load.
- Mobile `write_synced` captures the `AppHandle` and writes through
  `clipboard::MobileClipboard`; a failure is dropped like on desktop.
- The auto-sync sender channel is kept on mobile (`Outgoing`), not dropped.
- `commands::queue_outgoing(autosync, read)` holds the testable rule:
  off → no read; read error → error; accepted → `Some(text)`.
- Paste denied in `sync_clipboard_now` returns the existing
  `clipboard unavailable: denied` error; the UI ignores it silently on the
  automatic call (no alert on every foreground).

## Verification

- Rust and UI unit tests for every rule above; all AGENTS.md gates.
- Windows ↔ Windows cannot be run here on two machines; the iPhone run needs
  an iOS CI build, blocked by GitHub billing at the time of writing. Both are
  reported as **not verified** until the owner runs them.
