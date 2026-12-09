# PV-28 — Hybrid LAN and relay transport (design)

Date: 2026-12-09. Size: a project. Requirement: FR-10 (send across
networks). Depends on PV-26 (Go relay) and PV-27 (end-to-end TLS over any
byte stream).

## Intent

Two paired devices on different networks cannot reach each other today:
every send dials a LAN address. Notion PV-28 asks for LAN preference, a
relay fallback, no duplicates when the path changes, and reconnect, with
three acceptance criteria:

1. A device on another network receives what is sent.
2. Switching paths does not deliver a message twice.
3. Real test results and limits are recorded.

## Goals

- A relay setting in the app: address and server certificate pin. Empty
  means no relay and no connection to any server (the default).
- With a relay set, the app keeps one session to the relay, receives from
  paired devices through it, and sends through it when the LAN fails.
- One message id per user send, reused on every path and every retry, so
  the receiver's `Seen` drops a second copy.
- `docs/verification/PV-28.md` with the acceptance table, gates and limits.

## Non-goals

- No relay deployment, operator token or config for the relay (PV-29).
- No store-and-forward: a device that is not connected to the relay misses
  what is sent through it, as in PV-26.
- No racing of LAN and relay (approach 2 below).
- No relay status screen. A bad setting shows an error when saved; a relay
  that cannot be reached shows as "device offline" when sending.
- No change to discovery, pairing or the relay server.
- No claim for macOS, iOS, Linux or Android: only Windows is run.

## Anti-goals

- A message sent once shows up twice on the receiver.
- The app connects to any server while the relay setting is empty.
- The relay, or anyone on its path, reads or changes content (PV-27 holds:
  only TLS records between the two devices cross the relay).
- One slow or broken link stalls the relay session for other peers.

## Constraints

- AGENTS.md: no comments in code or config, tests explain intent, coverage
  at least 95 % for `src-app`, `src-core` and `relay`, IPC allow-list kept
  tight, all external input checked.
- No new dependency: `tokio-rustls`, `rustls` and `tokio` are already used.
- Relay protocol is fixed by PV-26: TLS 1.3, ALPN `pastevia-relay/1`,
  client certificate = the device identity, frames HELLO, SEND, DELIVER,
  PING, PONG, NACK, 512 KiB frame cap, idle close at 90 s.
- Tests run on one machine. No run across two real networks is possible
  from here; the verification record says so.

## Approaches

The user picked approach 1.

- 1 (picked): in order. Try LAN addresses first within a short budget, then
  the relay. Little code and easy to test. A device that moved networks but
  still has a stale manual address waits for the LAN budget first.
- 2: race (happy eyeballs). Start LAN, start the relay too after about
  300 ms, the first ack wins and the other is cancelled. Faster in the
  stale-address case, but both paths may carry the data, cancellation runs
  mid-send, and full test coverage is harder.

Relay setting (picked by the user: A):

- A (picked): one setting in the Settings screen, address plus pin; empty
  means off.
- B: a built-in default relay. Ties the app to a server nobody runs yet
  and turns the relay on without the user choosing it.
- C: settings file only, no UI. Users could not set it.

## Design

### Setting

- `Settings.relay: Option<Relay>`, `#[serde(default)]`, where `Relay` has
  `addr: String` (`host:port`) and `pin: String` (SHA-256 of the relay
  certificate DER, 64 lowercase hex). Old settings files load unchanged.
- Validation at the IPC boundary and on load: host 1 to 253 bytes of
  letters, digits, `.`, `-`, or an IPv4/IPv6 literal (IPv6 in brackets);
  port 1 to 65535; pin exactly 64 hex characters (stored lowercase). An
  invalid file value loads as `None`.
- IPC commands `relay_config` (get) and `set_relay` (set, or clear with
  `null`), added to the capability allow-list. Saving restarts the relay
  session.
- UI: in the existing settings area, two inputs (address, pin), Save and
  Clear, an error line on invalid input, Thai and English strings.

### Relay session

- Runs only while a relay is set and the device has an identity. One task
  owns the TLS connection to the relay.
- TLS 1.3 client with the device identity as client certificate, ALPN
  `pastevia-relay/1`, SNI from the host, and a verifier that accepts only
  a server certificate whose SHA-256 equals the pin (no CA, no name
  check), like the LAN pinning in `transport/tls.rs`.
- HELLO lists the full 32-byte fingerprint (the relay's device id) of
  every paired peer, not the 16-byte `device_id()` (up to 64; more are cut
  and the limit recorded). Pairing or revoking restarts the session with
  the new list. With no paired peer there is no session, because the relay
  refuses an empty HELLO (builder call).
- PING after 30 s with no frame sent; a missing PONG or any read error
  ends the session.
- Reconnect after a lost session with the existing `Backoff` delays, held
  at the cap instead of giving up (today's `Backoff::delay` returns `None`
  after `max_attempts`; the session keeps the cap delay instead). A pin mismatch also retries at the cap;
  it surfaces only as "device offline" when sending.

### Links over the relay

- Each link is a `tokio::io::duplex` pair: one end goes to `dial_stream`
  or `accept_stream` (PV-27, unchanged TLS and WebSocket), the other end is
  pumped to and from relay frames by the session.
- Payload of SEND and DELIVER: 1 role byte, then a 4-byte link id
  (big-endian), then the link bytes. Role 0: from the side that dialed
  the link. Role 1: from the side that accepted it. The dialer picks a
  random link id.
- A device may dial a peer while that peer dials it: the two links differ
  by role, so their bytes never mix. This answers PV-27's open "who dials".
- Role 0 with an unknown link id from a paired peer opens an accepted link
  that runs `run_receiver` into the same `Sink` as the LAN listener. Role
  1 with an unknown link id, or a DELIVER from a sender that is not paired,
  is dropped.
- At most 4 accepted links per peer; a fifth ends the oldest.
- Link bytes are cut into SEND frames of at most 64 KiB.
- Each link has a bounded inbound queue. A link whose queue is full is
  ended, never the session: one slow link cannot stall others.
- NACK 1 for a target ends every link to it with "device offline". NACK 2
  ends every link to it with a retryable error (a frame was lost and TLS
  cannot recover). A lost session ends every link.
- A link removes itself from the session when either end is dropped.

### Sending

- `send_once` and `send_image_once` take the message id instead of making
  one. The command creates it once per user send (text, image, auto-sync).
- Order: LAN addresses as today (mDNS, last good, manual), then the relay
  until `SEND_LIMIT` (text, 10 s) or `IMAGE_SEND_LIMIT` (image, 60 s) runs
  out.
- LAN budget (builder call): 2 s per address for reaching the peer (TCP
  connect, TLS and WebSocket, that is `Config::connect_timeout`). `greet`,
  the transfer and the wait for the ack keep today's timeouts, so a large
  image on a working LAN is never cut and moved to the relay.
- With a relay set, a paired device with no LAN address is sent to through
  the relay instead of failing with "device offline"; the UI send button is
  enabled for it (builder call: without this, criterion 1 cannot pass).
- Auto-sync follows the same order, so with both auto-sync and a relay set
  the clipboard also goes through the relay (picked by the user: 1a). The
  relay sees size and timing of each copy, never content.
- Final errors stop at once on any path: `Rejected(reason)` from the
  receiver and "device not trusted". Every other LAN error, including a
  sent message with no ack, moves on to the relay with the same id.
- On the relay a link that ends with a retryable error is dialed again
  with the same id, up to 3 links per send. NACK 1 gives "device offline"
  at once.
- No relay set: behaviour is as today, except the LAN budget does not
  apply.
- A relay success does not touch `LastGood`.

### Receiving and dedup

- The relay path and the LAN listener share one `Sink`, so one `Seen` (64
  ids) covers both. A message delivered over LAN whose ack was lost and
  then sent again over the relay is dropped as already seen.

### Tests

- Unit tests with an in-process fake relay in Rust (TLS with a test
  certificate, the PV-26 frame rules) for: HELLO content, PING, reconnect
  with backoff, pin mismatch refused, role and link id routing, both sides
  dialing at once, NACK 1 and NACK 2, link queue overflow, unpaired sender
  dropped, frame cut at 64 KiB.
- Path tests with a fake LAN: LAN success uses no relay; LAN failure falls
  to the relay; no relay set keeps today's errors.
- Dedup regression: the LAN path delivers but its ack is lost, the relay
  path delivers again, and the receiver's inbox holds one entry. Control:
  the same run with a new id per attempt holds two.
- An end-to-end test that builds and runs the Go relay from `relay/` and
  sends text and an image between two Rust devices through it. It is
  `#[ignore]` (it needs Go) and run by hand for the record.
- UI tests for the relay setting: load, save, clear, error.
- Settings tests: old file without `relay`, invalid values on load.

## Accepted limits

- No flow control through the relay (picked by the user: 2a). The relay
  queues at most 1 MiB per receiver session, so a large image to a receiver
  that reads slower than the sender writes gets NACK 2 on every try and
  fails. Text is not affected. Recorded in `docs/verification/PV-28.md`;
  sender pacing is later work.

## Left to the builder

- Module layout (for example `transport/relay.rs` for the session and
  links, the send order in `sync.rs` or `commands.rs`).
- Duplex and queue sizes, as long as a 512 KiB frame fits and the overflow
  rule holds.
- Error labels shown to the user, reusing existing labels where they fit.
