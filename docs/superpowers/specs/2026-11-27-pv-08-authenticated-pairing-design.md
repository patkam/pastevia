# PV-08 — Authenticated pairing spike (design)

## Intent

NFR-01: every LAN link is encrypted and authenticated. PV-08 picks the
library, reviews the threat model, records the decision in an ADR, and puts
mutually authenticated TLS into the PV-07 transport so the loopback-only
barrier is replaced by a real one. Acceptance (Notion PV-08): evidence of
MITM and replay protection; no home-made cryptography; real test results and
limits recorded. PV-09 builds the user-facing pairing on top (code display,
key store, revoke).

## Amendment after final review (2026-11-27)

- The 12-digit code below is withdrawn. A man in the middle playing the
  server can vary its CertificateVerify nonce (or use Ed25519) cheaply, so
  the exporter can be ground at 10^8 to 10^9 tries per second, not 10^6.
  The user chose to move the comparison code to PV-09, built with
  commit-then-reveal over the channel binding (ADR 0001).
- `PairingLink` exposes `channel_binding() -> [u8; 32]` instead of
  `pairing_code()`.
- Normal links take `Tls::pinned(identity, peers)`; `Trust` is
  crate-private; pairing uses `PairingListener` and `dial_pairing` only, so
  no public call can build a `WsLink` that trusts any certificate.
- `Listener::accept` runs TLS handshakes side by side (up to 16), so a peer
  that connects and stays silent no longer stalls the listener.

## Goals

- `src-core/src/transport/tls.rs`: device identity (self-signed certificate
  and key), the fingerprint, the trust rule (pinned fingerprints or pairing
  mode), rustls client and server configs with custom certificate verifiers,
  and the 12-digit pairing code.
- `ws.rs` runs WebSocket over that TLS stream only. No plaintext path is left.
- `docs/adr/0001-lan-tls-pairing.md`: threat model, options, decision.
- `docs/verification/PV-08.md`: acceptance evidence, gates, limits.

## Non-goals

- No OS credential store; the identity lives in memory (PV-09).
- No pairing UI, no `pair.request` / `pair.response` envelopes, no rate limit
  on pairing attempts, no revoke (PV-09). The ADR states these are required
  before pairing reaches users.
- No message-id duplicate window (sync engine). TLS covers network replay;
  a paired peer that resends the same `messageId` is a sync-engine concern.
- Not wired into Tauri, the watcher or the UI. Nothing listens in the app.

## Anti-goals

- No home-made cryptography: handshake, record encryption, signatures and
  hashing all come from rustls and ring. Our code only compares fingerprints
  and formats the code.
- A certificate must never be accepted without proof that the peer holds its
  key: the custom verifiers check the fingerprint and then call rustls'
  TLS 1.3 signature check.
- Clipboard text, keys and fingerprints never appear in an error or log;
  `TransportError` keeps fixed labels.
- No plaintext fallback, no TLS 1.2, no 0-RTT.

## Approaches

- **rustls + per-device self-signed certificate + pinning (picked).** Named
  first in the architecture page; tokio-tungstenite runs over any async
  stream, so PV-07 code stays. TLS 1.3 gives forward secrecy and replay
  protection on the wire. Cost: custom verifiers (small, but security
  code), three new crates.
- Noise XX through `snow` + code check. Fewer moving parts than X.509, but a
  second framing layer under WebSocket and less audited bindings. Declined;
  stays the fallback in the ADR.
- Plain TLS with a CA / web PKI. Not possible on a LAN without accounts.
  Declined.

Crypto provider: `ring`, not `aws-lc-rs` (needs cmake and NASM on Windows).

## Design

### Identity and trust (`tls.rs`)

- `Identity::generate()`: rcgen ECDSA P-256 key and a self-signed
  certificate (subject alt name `pastevia`, long validity; dates are not
  checked by our verifiers). Holds the cert DER and key DER.
- `Fingerprint([u8; 32])`: SHA-256 of the certificate DER (ring `digest`).
  `Identity::fingerprint()`.
- `Trust::Pinned(Vec<Fingerprint>)` or `Trust::Pairing`. Pinned accepts only
  a listed fingerprint; Pairing accepts any certificate (still with proof of
  key) so the two users can compare the code.
- Verifiers: one `ServerCertVerifier` and one `ClientCertVerifier`, both
  driven by `Trust`. End-entity certificate only, intermediates refused.
  TLS 1.2 signature check returns an error; TLS 1.3 check delegates to
  `rustls::crypto::verify_tls13_signature` with ring's algorithms. Client
  authentication is mandatory. Server name is ignored (fixed `pastevia`).
- Configs: TLS 1.3 only, ring provider, server `max_early_data_size = 0`,
  client early data off. Built once per `Tls { identity, trust }`.

### Pairing code (decided: 12 digits)

- After the handshake, both sides call rustls `export_keying_material` with
  label `EXPORTER-pastevia-pair-v1` and no context, take 8 bytes as a
  big-endian `u64`, and show `% 10^12` as 12 digits in three groups of four
  (`1234 5678 9012`).
- Why not a hash of the two fingerprints (as the architecture page
  sketched): an attacker can grind certificates offline, without a time
  limit, until a short hash matches.
- Why 12 digits, not 6: a man-in-the-middle acting as the server to A sees
  A's ClientHello first and can grind its own key share until A's exporter
  code matches B's, which it already knows. Its only limit is A's handshake
  deadline (`connect_timeout`, 5 s). At a generous 10^6 handshakes per
  second that is about 5·10^6 tries against 10^12 codes, a success chance
  near 5·10^-6 per attempt; PV-09's rate limit bounds the attempts. Six
  digits would fall almost surely. Declined alternatives (user's choice):
  SPAKE2 with a typed code (less audited crate, our own binding to TLS) and
  commit-then-reveal (a protocol we would design). The ADR records the
  margin and that it depends on the handshake deadline.

### Pairing links

- `dial_pairing(addr, identity, cfg)` and `Listener::accept_pairing(cfg)`
  return a `PairingLink`, not a `WsLink`. It has no `Link` impl, so it
  cannot carry `clipboard.sync`; it exposes only `pairing_code()` and
  `peer_fingerprint()`. PV-09 adds the pair messages and the user check.
- Normal links (`dial` / `accept`) use `Trust::Pinned` only. `Tls` is
  immutable once built (my call); after a pairing PV-09 builds a new one and
  binds again.

### WebSocket over TLS (`ws.rs`)

- `dial(addr, own_id, tls, cfg)`: TCP, TLS client handshake, WebSocket
  handshake to `wss://pastevia/`, all under `connect_timeout`.
- `Listener::bind(addr, tls)` (any address now) and `accept(own_id, cfg)`:
  TLS server handshake, then WebSocket, under `connect_timeout`.
- The loopback check is removed; the barrier is now "TLS with a trusted or
  pairing-mode certificate, or no link". `TransportError::Insecure` becomes
  `Untrusted` (certificate not pinned, or no client certificate).
- A dialer rejected by the server learns it from the TLS alert on its first
  read, during the WebSocket handshake; `bad_certificate`,
  `certificate_required` and `unknown_ca` alerts map to `Untrusted` there
  (my call). `run_sender` keeps its backoff and ends in `GaveUp`; stopping
  early on `Untrusted` is left to the caller (recorded as a limit).
- The peer's `origin_device_id` is not bound to its certificate in PV-08;
  pinning is by fingerprint only. The ADR assigns the binding to PV-09
  (my call).
- Everything else in PV-07 (frame caps, reject on bad frame, lifecycle)
  stays.

### Dependencies

`rustls` 0.23 (default features off; `ring`, `std`), `tokio-rustls` 0.26
(default off; `ring`), `rcgen` 0.14 (default off; `ring`). Licenses:
rustls Apache-2.0/MIT/ISC, ring Apache-2.0 AND ISC, rcgen MIT/Apache-2.0;
all fit MIT distribution. `ring` is pulled in by rustls anyway.

## Tests (evidence)

- MITM: pinned client meets a server with another identity → `Untrusted`;
  server with a pin list refuses an unknown client certificate and a client
  with none; a TLS-terminating proxy between two pairing-mode peers yields
  different exporter values on the two sides (compared as bytes, so the test
  is deterministic); an honest pair sees the same code and each other's
  fingerprint; a `PairingLink` cannot be handed to `run_sender` (compile-time,
  noted, not tested).
- Proof of key: the verifier rejects a TLS 1.3 signature that does not match
  the certificate's key (unit test on the verifier).
- Replay: a proxy records the client's bytes from a real session, then
  replays them on a new connection to the same listener; the handshake fails
  and nothing is delivered.
- No TLS 1.2: a client limited to TLS 1.2 cannot connect.
- Plaintext: a raw `ws://` client cannot get an envelope through.
- PV-07 loopback tests keep passing over TLS. Coverage gate 95 % for
  `src-core`.

## Left to the builder

- Module layout inside `tls.rs`, test helper names, exact proxy code.
- Certificate validity window, as long as verifiers ignore dates.
