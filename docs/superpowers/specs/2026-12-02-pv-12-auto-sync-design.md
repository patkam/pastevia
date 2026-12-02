# PV-12 — Opt-in auto sync and loop prevention (design)

Date: 2026-12-02. Size: a project. Requirements: FR-05, FR-06. Depends on
PV-04 (clipboard watcher) and PV-11 (manual text sync).

## Intent

With auto sync on, a copy on one paired Windows PC lands in the clipboard of
the other paired PCs without pressing "send". It is off by default, it must
never bounce text back and forth, and pausing a device stops sync with it at
once. Notion PV-12 acceptance criteria:

1. Default off.
2. Copying back and forth does not loop.
3. Pause stops at once.
4. Real test results and limits are recorded.

Notion objective: dedupe by message ID, suppress the app's own clipboard
write, pause per peer.

Today `WindowsWatcher` (PV-04) reports every clipboard change, including the
app's own writes, but is not started by the app. `sync::serve` (PV-11) puts
received text into the in-memory `Inbox` only; nothing writes it to the
clipboard. `sync::send_to` sends one text to one paired device.

## Goals

- One "Auto Sync" switch in the main window, off at every app start.
- While on: each user copy (debounced, password-manager content already
  skipped by the watcher) is sent once to every paired device that mDNS
  currently lists and that is not paused.
- Latest wins, in order: one send runs at a time; copies made while a send is
  in flight collapse to the newest, which is sent next. Peers always end on
  the last text copied, never on an older one.
- While on: text received from a paired device that is not paused is written
  to the local clipboard, marked so Windows does not upload it to Cloud
  Clipboard, and still added to the `Inbox` as today.
- No loop: a received text written to the clipboard is never sent back out,
  and a text equal to the last synced one is neither sent nor written.
- A frame whose `message_id` was already delivered is ACKed but not
  delivered again (dedupe by message ID).
- Pause per paired device: no sending to it and no clipboard write of its
  texts, from the next copy or received text on.
- While off: the watcher is stopped, so the app does not read the clipboard
  at all.

## Non-goals

- Persisting the switch or the paused set. Both live in memory and reset on
  every start (user decision). Settings storage is PV-13.
- Tray, connection status, or showing auto-sync errors (PV-13, FR-07).
- Retry or queueing of auto-sync sends. A failed send is dropped.
- Sending to manually entered addresses (same rule as PV-11).
- Ordering or convergence when two devices copy different texts at the same
  moment (see Known limits).
- macOS, Linux, mobile.

## Anti-goals

- Reading the clipboard while auto sync is off.
- Logging or displaying clipboard content anywhere new (no `Debug` that
  prints it, no error string that carries it).
- Any path where a paused or revoked device is sent text or has its text
  written to the clipboard.

## Constraints

- AGENTS.md: native APIs behind traits, mocks for system and network, all
  gates green, coverage ≥ 95 % (`lib.rs`, `watcher/win32.rs`,
  `clipboard/system.rs` are excluded from `cargo cov`, so logic that must be
  covered lives outside them).
- Tauri IPC allow-list: each new command gets its own permission in
  `capabilities/default.json`.
- Only Windows can be tested here; two-machine LAN delivery cannot.

## Approaches

- **A. Remember the last synced text (picked).** One `last` slot shared by
  both directions. A copy equal to `last` is not sent; otherwise `last` is
  set and the text is sent. A received text equal to `last` is not written;
  otherwise `last` is set and the text is written. The watcher then sees the
  app's own write, finds it equal to `last` and stays silent. Portable and
  fully unit-testable; works for three or more devices. Cost: copying the
  same text again is not re-sent (the peers already have it).
- **B. Win32 clipboard sequence number.** Remember the sequence number after
  the app's own write and skip that change in the watcher. Re-copying the
  same text is still sent, but the code is Windows-only, lives in the
  coverage-excluded `win32.rs`, and races between the write and the number
  read. Not picked.
- **Origin tag in the protocol.** Dropped: the watcher cannot tell where the
  clipboard content came from, so A or B is still needed.

Dedupe by message ID does not stop loops (each forward gets a new ID) and
auto sync has no retry, but the user chose to keep it: it costs a few lines
and guards against a repeated frame from a paired peer or a later retrying
sender.

Decided after the builder check (user picked the recommended option both
times):

- **Send ordering.** Parallel one-shot sends could land T2 before T1 and
  leave the peer on the older text. Picked: a single sender task fed by a
  `tokio::sync::watch` channel (latest wins). Rejected: accept the reorder
  and record it as a limit.
- **Cloud Clipboard.** An unflagged write lets Windows upload synced text to
  Microsoft's cloud, against the no-server principle. Picked: write with
  arboard's `SetExtWindows::exclude_from_cloud()` only, so the text still
  shows in Win+V history. Rejected: also `exclude_from_history` (hides it
  from Win+V and other clipboard managers); no flag (record as a limit).
  Side effect: the watcher's `is_sensitive` treats the app's own write as
  sensitive and skips it, a second guard next to `last`, which stays the
  primary one.

## Design

### Core: `src-core/src/autosync.rs` (new, portable, covered)

```rust
pub struct AutoSync { /* Mutex<State> */ }
struct State { on: bool, paused: HashSet<String>, last: Option<String> }
```

`State` keys devices by `Fingerprint::device_id()`, the id the UI already
uses. No `Debug` impl prints `last`.

- `new()`: off, nothing paused, `last = None`.
- `set_on(bool)`, `is_on()`.
- `set_paused(id, bool)`, `paused() -> Vec<String>`.
- `outgoing(&str) -> bool`: true only when on and the text differs from
  `last`; on true, `last` becomes the text.
- `incoming(from_id, &str) -> bool`: true only when on, `from_id` not
  paused, and the text differs from `last`; on true, `last` becomes the text.
- `targets(&self, peers, devices) -> Vec<(Fingerprint, SocketAddr)>`: every
  paired peer that is not paused and has a non-manual mDNS entry, using the
  same lookup as `commands::send_target`.
- `run_sender(rx: watch::Receiver<Option<String>>, send_all)`: async loop,
  portable and covered. On each change it takes the newest text
  (`borrow_and_update`) and awaits `send_all(text)` before looking again, so
  sends never overlap and texts copied meanwhile collapse to the newest.
  `send_all` computes `targets` at send time (so a pause applies to the next
  send) and sends to all targets concurrently, waiting for all to finish.

Turning auto sync off does not clear `last` (my call: keeps a just-received
text from being sent back if the user toggles quickly).

### Dedupe: `Seen` in `sync.rs`

A bounded set of the last 64 delivered `message_id`s (`VecDeque<Uuid>` with
linear lookup; 64 is small). `insert(id) -> bool` is false for a repeat.
`serve` owns one `Seen` shared by all links, so a repeat on a new connection
is caught too.

To give `serve` the id, `transport::run_receiver` delivers
`(Uuid, String)` instead of `String`. Its other callers (tests in `ws.rs`)
take `.1`. The ACK is still sent for a repeat, so a retrying sender stops.

### Receive path (`sync::serve`)

`serve` gains the peer's device id per link (from `peer_fingerprint()`), the
`Arc<AutoSync>` and a clipboard writer `Arc<dyn Fn(&str) + Send + Sync>`.
For each delivered `(id, text)`:

1. `seen.insert(id)` false → drop.
2. `inbox.push(name, text)` (unchanged behaviour).
3. `autosync.incoming(device_id, &text)` true → call the writer.

The writer in the app calls a new `SystemClipboard::write_text_no_cloud`
(`clipboard/system.rs`: arboard `set().exclude_from_cloud().text(..)`) on a
blocking thread; its error is dropped (fixed-label errors only, nothing
logged). The existing `write_text` used by the manual copy buttons is
unchanged. Tests pass a fake that records writes; the flag itself is checked
by an ignored real-clipboard test that reads `CanUploadToCloudClipboard`
back as 0.

### Send path (app wiring in `lib.rs`)

New managed state `Watcher(Mutex<Option<WindowsWatcher>>)` plus
`Arc<AutoSync>`.

- `set_auto_sync(on: bool)`: on → `autosync.set_on(true)` and start the
  watcher if none runs; off → `set_on(false)` and stop it. Start failure
  turns auto sync back off and returns "auto sync unavailable".
- At setup, create the `watch` channel and spawn `autosync::run_sender` on
  the Tauri runtime with a `send_all` that runs `sync::send_to` for each
  target. Results are dropped.
- Watcher callback: `if autosync.outgoing(&text)`, `tx.send_replace(Some(text))`.
  It never blocks, as `WindowsWatcher::start` requires.
- `set_paused(id: String, paused: bool)`: validates `id` as a paired device
  id (as `revoke_from` does), then `autosync.set_paused`.
- `auto_sync_state() -> { on: bool, paused: Vec<String> }`, so the UI shows
  the real state after a reload.

Three new commands, three new permissions in `capabilities/default.json`.
Portable validation lives in `commands.rs` so it is covered.

### UI (`src-app`)

- `App.tsx`: a labelled switch (checkbox) "Auto Sync", unchecked at start,
  set from `auto_sync_state` on load; toggling calls `set_auto_sync` and
  shows the fixed error on failure.
- `PairedList`: per device a "หยุดชั่วคราว" / "ทำต่อ" button with
  `aria-pressed`, calling `set_paused`. The manual "ส่ง" button is not
  affected by pause (pause covers auto sync only — my call; manual send is an
  explicit user act).

## Tests

- `autosync.rs` unit tests: default off (`outgoing`/`incoming` false); on →
  first copy sent, same text again not sent, different text sent; received
  text equal to `last` not written; a received then echoed text is not sent
  back (the loop case: `incoming(T)` true, then `outgoing(T)` false); paused
  sender not written, paused peer not in `targets`; unpause restores both;
  manual and unlisted devices not in `targets`.
- Two-device simulation test: two `AutoSync`s and fake clipboards wired
  through direct calls; a copy on A ends on B and nothing returns to A.
- `run_sender` (paused tokio clock, fake `send_all`): two texts sent in
  order; three texts pushed while the first send is blocked give exactly
  two sends, the first and the newest; sends never overlap.
- `Seen`: repeat false, 65th id evicts the oldest.
- `serve` over real loopback TLS (as PV-11 tests): with auto sync on the fake
  writer receives the text; with it off or the sender paused it does not; the
  inbox gets it in every case.
- Transport: a repeated envelope on one link is ACKed twice and delivered to
  `serve` once.
- `commands.rs`: `set_paused` id validation.
- UI (Vitest): switch starts off and reflects `auto_sync_state`; toggle calls
  `set_auto_sync`; pause button toggles and calls `set_paused`; error shown.

## Verification record

`docs/verification/PV-12.md`: gate results, the acceptance table with the
test that proves each line, and the known limits below.

## Known limits (to record)

- Two-machine LAN, firewall and real clipboard round trip not tested; loop
  prevention is proved by unit and loopback tests only.
- Simultaneous copies of different texts on two devices can leave each
  device with the other's text (no loop, no convergence).
- Re-copying the text that was last synced is not sent again.
- A failed auto-sync send is silent until PV-13 adds status.
- If the clipboard write fails, `last` already holds the text, so copying
  that same text by hand is not sent.
- Pause does not cancel a send already in flight.
- Copies made while a send is in flight are dropped except the newest.
- Synced text is kept out of Cloud Clipboard but still appears in Win+V
  history. Text written by the manual copy buttons is not flagged.

## Left to the builder

- Exact names, module layout inside `autosync.rs`, and how the watcher
  callback reaches `Discovery` (an `AppHandle` clone is fine).
- Whether the clipboard writer runs via `spawn_blocking` or a plain thread.
- Test helper shapes.
