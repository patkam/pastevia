# PV-27 — End-to-end encryption through the relay (design)

Date: 2026-12-09. Size: a project. Requirements: FR-10 (send encrypted data
across networks), NFR-01 (authenticated encryption, no content in logs).
Depends on PV-26 (Go relay).

## Intent

The PV-26 relay forwards opaque payload bytes between two devices that list
each other. Today nothing encrypts those bytes end to end: the relay, or
anyone who controls it, could read and change clipboard content. Notion
PV-27 asks for an audited envelope protocol with key rotation and replay
defense, and three acceptance criteria:

1. The relay cannot decrypt.
2. Tampered or replayed data is rejected.
3. Real test results and limits are recorded.

## Goals

- Two paired devices run the same pinned, mutually authenticated TLS 1.3
  link they use on the LAN (`Tls::pinned`, then WebSocket, then
  envelopes) over any byte stream, so the relay carries only TLS records.
- Rust tests with an in-memory relay that sees, records and can change
  every byte prove each acceptance criterion.
- `docs/verification/PV-27.md` with the acceptance table, gates and limits.
- ADR 0001 gets an amendment for the relay path.

## Non-goals

- No Rust relay client, no SEND/DELIVER framing in Rust, no app or UI
  change (PV-28). The user picked option A: prove the encryption layer
  without the real Go relay.
- No change to the Go relay.
- No store-and-forward and no recovery from a lost frame inside one link:
  a lost frame ends the link and the caller reconnects.
- No new long-term keys and no change to pairing.
- No rule for which device dials when both try at once (PV-28).

## Anti-goals

- Any cryptography of our own: no new cipher, MAC, nonce, counter or
  key-derivation code. Everything comes from rustls.
- A path where envelopes cross the relay without TLS.
- A link over the relay that trusts a certificate the device has not
  pinned.

## Constraints

- AGENTS.md: no comments in code or config, tests explain intent, Rust
  coverage at least 95 % (`cargo cov`), clippy with `-D warnings`.
- No new dependency. rustls 0.23.46 (ring), tokio-rustls 0.26 and
  tokio-tungstenite are already used.
- Windows is the only platform run.

## Approaches

Picked by the user: 1.

1. **Run the existing TLS 1.3 link end to end over the relay (picked).**
   The relay byte stream carries a normal `Tls::pinned` session.
   - Relay cannot decrypt: keys come from ECDHE between the two devices;
     each side checks the other's pinned certificate and its TLS 1.3
     signature.
   - Tamper: the AEAD check fails and the link closes.
   - Replay inside a link: the record sequence number is part of the AEAD
     nonce, so a repeated, dropped or reordered record fails.
   - Replay of a whole recorded session: the handshake has fresh randoms
     and ECDHE shares on both sides; 0-RTT and resumption are off, so a
     replayed flight cannot complete.
   - Key rotation: fresh keys on every link; rustls sends a TLS 1.3
     KeyUpdate by itself before a key reaches its AEAD confidentiality
     limit (`PreEncryptAction::RefreshOrClose` in rustls
     `common_state.rs`).
   - Cost: a lost frame breaks the link (reconnect needed); one side must
     be the TLS client; `WsLink` must become generic over its stream.
2. HPKE (RFC 9180) per message, with new X25519 keys exchanged at pairing.
   Survives lost frames and allows store-and-forward, but needs a new crate
   whose audit is not confirmed, a replay window, sender authentication and
   a rotation scheme of our own, and a pairing change. Conflicts with ADR
   0001 ("no cryptography of our own").
3. Noise through `snow`. The ADR 0001 fallback; a less audited library, a
   new dependency and new static keys or our own binding to the
   certificate.

## Design

### Link over any stream

- `WsLink` becomes generic over the stream under TLS:
  `WsLink<S = TcpStream>`. The default keeps every existing caller and
  type unchanged.
- Two new public functions in `transport/ws.rs`, exported from
  `transport.rs`:
  - `dial_stream(io, own_id, tls, cfg)`: TLS client handshake with
    `tls.client()` over `io`, then the WebSocket client handshake, then
    `WsLink::new`. The whole step runs under `cfg.connect_timeout`.
  - `accept_stream(io, own_id, tls, cfg)`: the same as server with
    `tls.server()`.
  - `io: S` where `S: AsyncRead + AsyncWrite + Unpin + Send`.
- The TCP paths keep their behaviour: `dial` calls `dial_stream` after
  `TcpStream::connect`. `Listener::accept` keeps its parallel handshakes
  (16 at once) and only shares the WebSocket step and `WsLink::new`.
- Everything above TLS is unchanged: `still_trusted` (revoke), the device
  id check on each envelope, frame caps and error mapping.
- PV-28 turns relay frames into such a stream (for example with
  `tokio::io::duplex`) and decides which side dials.

### Key rotation

- Fresh traffic keys per link (TLS 1.3 handshake with ECDHE).
- Within a link, rustls rotates before the AEAD limit by itself.
- No timer-driven `refresh_traffic_keys()`: with keys per link and the
  automatic update it adds code without closing a named threat. A test
  calls `refresh_traffic_keys()` mid-link and requires the link to keep
  working, so a later timer is known to be safe.
- Long-term identity keys rotate only by re-pairing (unchanged).

### What "the relay cannot decrypt" means here

- The relay has no private key of either device and no pinned
  certificate, so it cannot finish a handshake with either side.
- A relay that answers with its own certificate (a man in the middle)
  is refused by both sides as `Untrusted`.
- The relay still sees record sizes, timing and who talks to whom
  (PV-26 accepted risk).

## Tests (the acceptance evidence)

All tests use an in-memory relay: two `tokio::io::duplex` pairs and a copy
task in the middle that records every byte and can drop, change, repeat or
inject bytes.

- Round trip: an envelope with a marker text passes both ways through the
  relay with `dial_stream` and `accept_stream`.
- Relay sees only TLS: the recorded bytes parse completely as TLS records
  (type 20 to 23, version `0x0303`, length at most 16 KiB + 256) and do not
  contain the marker. Control: the same exchange with WebSocket over the
  bare stream (no TLS) shows the marker and fails the record parser, so the
  check is shown to bite.
- Man in the middle: a relay that terminates TLS with its own identity is
  refused on both sides (`Untrusted`) and receives no envelope.
- Tamper: one byte flipped in an application data record after the
  handshake; the receiver gets an error and no envelope.
- Replay inside a link: one recorded application data record sent twice;
  the receiver gets an error, and the envelope is delivered at most once.
- Drop and reorder: a record dropped, or two swapped; the receiver gets an
  error.
- Replay of a whole session: the client bytes recorded from a finished
  session are fed to a new `accept_stream`; it fails and delivers nothing.
- Key update: `refresh_traffic_keys()` on one side mid-link; envelopes
  still pass both ways.
- Revoke over the relay: removing the pin makes the open link refuse the
  next send or receive, as on the LAN.
- Existing TCP tests stay green, so the generic change breaks nothing.

## Gates

`pnpm lint`, `pnpm test`, `cargo fmt --check`,
`cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo cov`
(at least 95 % lines). The Go gates are run too, though `relay/` does not
change.

## Builder's calls

- Names `dial_stream` and `accept_stream`.
- No timer-driven key update (above).
- Tests live in the `ws.rs` test module next to the TCP tests.
- The verification doc states plainly that the real Go relay was not in
  the loop.

## Decided after the builder check

- The record check reuses `only_tls_records` from the `ws.rs` tests,
  which accepts `0x0301` in the first ClientHello record; the `0x0303`
  above means the record layer of TLS 1.3, not a stricter check.
- `dial` keeps `cfg.connect_timeout` around TCP connect, TLS and
  WebSocket together, so the TCP path does not change behaviour.
- The no-TLS control is built with tungstenite directly in the test
  module; product code gets no path without TLS.
- `wire_carries_no_plaintext` and `replayed_bytes_fail_handshake` (TCP)
  stay; the relay tests are added beside them and reuse their helpers.
- Recorded limit for PV-28: the PV-26 relay drops frames in normal use
  (NACK 2 when a queue is full, queued frames lost when a session is
  replaced). With this design a lost frame ends the link and the caller
  reconnects.
