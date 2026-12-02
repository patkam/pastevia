# PV-11 — Manual text sync (design)

Date: 2026-12-02. Size: a project. Requirement: FR-04. Depends on PV-03
(main UI), PV-06 (protocol v1), PV-10 (encrypted channel).

## Intent

The user picks a paired device, sends the text in the text box to it, and
the other device shows the incoming text with a button to copy it. Notion
PV-11 acceptance criteria:

1. Thai, URL and multi-line text can be sent.
2. ACK and the offline error are correct.
3. Real test results and limits are recorded.

Today the transport (`dial`, `Listener`, `greet`, `run_receiver`) exists and
is tested, but the app does not use it: nothing listens on 47321 and nothing
sends. PV-11 wires it in for one-shot, user-initiated sends.

## Goals

- Send: one button per paired device. One press dials once, greets, sends
  one `clipboard.sync`, waits for the ACK and tells the user "sent" or why
  not, within a few seconds.
- Receive: the app listens on 47321 (pinned TLS) from start-up and shows
  each incoming text with its sender's name and a copy button.
- Every failure is a fixed label, shown in Thai.

## Non-goals

- No automatic sync, no clipboard watcher wiring (opt-in sync is later
  work). Receiving never writes the clipboard; only the copy button does.
- No history: incoming texts live in memory only, at most 10, gone on exit.
- No retry queue, no background resend (`run_sender` stays unused by the
  app).
- No sending to devices reachable only through a manually entered IP. The
  user chose mDNS only.
- No replay window for repeated `messageId` (ADR 0001 gives it to the sync
  engine); a repeated message shows twice.

## Anti-goals

- Clipboard text in any log, error string or `Debug` output.
- A link to a device that is not pinned, or text delivered to a device other
  than the one the user picked.
- Reporting "sent" without an ACK for that exact `messageId`.

## Constraints

- AGENTS.md: native APIs behind traits, mocks for system and network,
  coverage ≥ 95 % in both `src-app` and `src-core`, Tauri IPC allowlist kept
  minimal, all external data checked.
- Capability must not grant `core:` permissions (existing test), so the UI
  polls instead of listening to events.
- 64 KiB text limit (NFR-03).

## Approaches

- **A. One-shot send + in-memory inbox + UI polling (picked).** Reuses
  `dial`, `greet`, `Listener` and `run_receiver`. The user learns the result
  within 15 s at worst: dial (5 s), the hello reply (5 s) and the ACK (5 s).
- B. `run_sender` with a queue per device. Rejected: retries up to 8 times
  (about 60 s) before any error, so "offline" is late; the UI would need to
  track queue state.
- C. A, but push incoming text with Tauri events. Rejected: needs a `core:`
  event permission that the capability test forbids, widening IPC for no
  gain.

## Design

### Core: `src-core/src/sync.rs` (new)

- `pub async fn send_once<L: Link>(link: &mut L, own_id: &str, text: String,
cfg: &Config) -> Result<(), TransportError>`: refuses text over
  `MAX_TEXT_BYTES` with `Rejected(TooLarge)` before sending; `greet`; sends
  one `ClipboardSync` with a fresh `messageId`; waits up to `reply_timeout`
  for the reply. `Ack` with the same id is success. `Reject` with the same id
  is `Rejected(reason)`. Anything else is `Unexpected`; a timeout is
  `Timeout`. Portable, tested with the mock link in `transport.rs` tests
  (made `pub(crate)` under `cfg(test)` if needed).
- `pub struct Inbox`: a mutex around a `VecDeque<Incoming>`, capacity 10,
  oldest dropped first. `Incoming { id: u64, from: String, text: String }`
  serialized for the UI; `id` is a counter so React keys are stable.
  `push(from, text)`, `list() -> Vec<Incoming>` (newest first).
- `pub async fn serve(listener: Listener, own_id: String, peers: Peers,
inbox: Arc<Inbox>, cfg: Config)`: loops on `listener.accept`. Each accepted
  link gets its own task: the sender's name is looked up in `peers` by
  `link.peer_fingerprint()`, an `mpsc` channel (capacity 1) feeds
  `run_receiver`, and a forwarder pushes each text into `inbox` with that
  name. An accept error is ignored and the loop continues (a refused or
  timed-out handshake must not stop the listener).

### Sender target lookup (`commands.rs`)

`send_target(peers, devices, id) -> Result<(Fingerprint, SocketAddr), String>`:

- `id` must pass `is_device_id`, else "invalid device id".
- The id must be in `peers`, else "device not paired".
- The id must be an mDNS entry (not manual) in the discovery list, else
  "device offline". Its `addr` is parsed as a `SocketAddr`.

After `dial`, the link's `peer_fingerprint()` must equal the picked peer's
fingerprint. Pinned TLS accepts any paired device, and mDNS is only a hint,
so a spoofed announcement could point the id at another paired device.
A mismatch closes the link and returns "device not trusted".

### Error labels (fixed English from Rust, Thai in the UI)

The split is by whether the `clipboard.sync` frame was written (builder
call): before it, the text cannot have arrived, so the device is offline;
after it, delivery is unknown, so the label must not say "offline".
`send_once` therefore reports which side of that line a failure fell on
(for example `Err((sent: bool, TransportError))`).

| Cause                                                                     | Label                  |
| ------------------------------------------------------------------------- | ---------------------- |
| bad id                                                                    | `invalid device id`    |
| not in paired list                                                        | `device not paired`    |
| not found by mDNS; `Io`, `Timeout` or `Closed` before the sync was sent   | `device offline`       |
| `Untrusted` at any point, or fingerprint mismatch                         | `device not trusted`   |
| text over 64 KiB, or `Rejected(TooLarge)`                                 | `text exceeds 64 KiB`  |
| `Timeout`, `Closed` or `Io` after the sync was sent                       | `no reply from device` |
| any other error (other rejects, a reject without id, unexpected messages) | `send failed`          |
| identity or paired list failed to load at start-up                        | the existing labels    |

All label mapping, the fingerprint check and the `send_text` orchestration
live in `commands.rs`/`sync.rs`, not `lib.rs`, so they are tested and count
toward coverage (builder call).

### Tauri (`lib.rs`)

- New state: `Arc<Inbox>`, and the listener status
  `Receiver(Result<(), String>)`.
- At setup, when trust loaded: bind `Listener` on `0.0.0.0:47321` with
  `Tls::pinned(identity, peers)` inside `tauri::async_runtime`, then spawn
  `serve`. A bind failure stores "receiver unavailable"; sending still works.
- `send_text(id, text)` (async): `send_target`, `dial`, fingerprint check,
  `send_once`, label mapping.
- `list_incoming() -> Result<Vec<Incoming>, String>`: the inbox, or
  `receiver unavailable` when the listener did not start, whether the bind
  failed or trust did not load (builder call: one label, so the UI does not
  repeat the pairing panel's trust error).
- `capabilities/default.json` and `permissions/autogenerated` gain
  `allow-send-text` and `allow-list-incoming`; the capability test lists
  them.

### UI (`src-app`)

- `PairedList`: each paired device gets a "ส่ง" button, enabled when the
  text box has text and the device id is among the mDNS devices from
  `list_devices`. Status "ส่งแล้ว" on success; Thai error text otherwise.
- New "ข้อความเข้า" section: polls `list_incoming` every 2 s (the existing
  `POLL_MS`), lists sender name and text (multi-line kept), each with a
  "คัดลอก" button calling `write_clipboard`. Empty: "ยังไม่มีข้อความเข้า".
  A receiver error shows once as an alert.

## Tests

- `sync.rs` with the mock link: ACK success; reject with same id; ACK for
  another id is `Unexpected`; silence is `Timeout`; text over the limit is
  refused before anything is sent; Thai, URL and multi-line samples
  (`clipboard::SAMPLES`) arrive unchanged; inbox cap and order.
- `commands.rs`: `send_target` for each label; manual entries are not
  targets.
- `ws.rs`-level test over real pinned TLS on loopback: `serve` + `dial` +
  `send_once` delivers each sample into the inbox with the right sender
  name; a send to a closed port gives `device offline`; a dial that reaches a
  different paired device gives `device not trusted`.
- UI (Vitest, mocked `invoke`): send button enabled/disabled, success and
  each error label, incoming list render and copy.
- Capability test updated.

## Verification record

`docs/verification/PV-11.md`: acceptance table, gate results, and limits:
two-device test on a real LAN (needs a second device), Windows Firewall
prompt for 47321, mDNS across machines, no replay window, no history.

The project owner decided that single-machine loopback tests over pinned
TLS, with these limits recorded, are enough to close PV-11 (as for PV-10).
No manual two-device step is planned.

## Left to the builder

- Where the mock link helpers live so `sync.rs` tests can use them.
- Exact React component split, as long as it follows `Pairing.tsx` style.
