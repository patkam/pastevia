# ADR 0001 — Authenticated TLS and pairing channel binding for LAN links

- Status: accepted (PV-08 spike), 2026-11-27; amended for PV-09, 2026-11-27;
  amended for PV-27, PV-28 and PV-30 (sections below)
- Requirement: NFR-01 (authenticated encryption, keys in the OS credential
  store, no content in logs); FR-03 (pairing confirmed on both devices)

## Context

Pastevia sends clipboard text between devices on the same LAN with no
server and no accounts. PV-07 built a WebSocket transport that refused every
non-loopback address because it was plaintext. PV-08 must pick the secure
channel and the pairing check, without writing any cryptography of our own.

## Threat model

| Threat                                     | Control                                                                                                                                                          | Owner               |
| ------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------- |
| Untrusted device on the LAN connects       | Mutual TLS 1.3; client certificate mandatory; only pinned fingerprints accepted on normal links; the sender stops when it gets `Untrusted` (fail closed)         | PV-08, PV-10        |
| MITM during pairing                        | TLS exporter channel binding differs on the two sides of a MITM (PV-08); users compare a commit-then-reveal code built on it, one session per arming (PV-09)     | PV-08, PV-09        |
| MITM after pairing                         | Pinned SHA-256 certificate fingerprint; the peer must prove the key with a TLS 1.3 signature                                                                     | PV-08               |
| Replay of recorded traffic                 | TLS 1.3 fresh keys per connection, no 0-RTT, no session resumption (PV-09); record sequence numbers inside a connection                                          | PV-08, PV-09        |
| Replay by a paired peer (same `messageId`) | Bounded message-id window                                                                                                                                        | Sync engine         |
| mDNS spoofing                              | mDNS is only a hint; identity is the pinned certificate                                                                                                          | PV-05, PV-08        |
| Clipboard poisoning, hostile data          | Strict decode, 64 KiB limit, frame caps, reject without crash (PV-06, PV-07); pairing links carry no envelopes                                                   | PV-06/07/08         |
| Lost device                                | Revoke removes its pin; verifiers and open links check the shared list at use time                                                                               | PV-09               |
| Key theft from disk                        | Certificate and private key in the Windows Credential Manager                                                                                                    | PV-09               |
| Leak through logs                          | Fixed error labels; `Fingerprint` Debug hides bytes; no text in errors                                                                                           | PV-06/07/08         |
| Denial of service                          | Each TLS handshake under `connect_timeout`, up to 16 at once, so a silent peer cannot stall the listener; bounded queue; pairing rate limit and request lifetime | PV-07, PV-08, PV-09 |

## Options

1. **rustls (ring) + self-signed certificate per device + fingerprint
   pinning + exporter channel binding (chosen).** Audited TLS stack;
   tokio-tungstenite runs over it unchanged; only certificate comparison is
   our code.
2. Noise XX through `snow` + code. Simpler than X.509, but a second framing
   layer under WebSocket and a less audited library. Kept as the fallback.
3. Web PKI / CA. Impossible on a LAN without accounts.
4. SPAKE2 with a typed 6-digit code. Defeats offline guessing by design,
   but needs a less audited crate and our own binding of the PAKE key to
   the TLS session. Declined by the project owner.
5. Commit-then-reveal before showing a 6-digit code (the pattern of
   Bluetooth numeric comparison and ZRTP). Required for the PV-09 code; see
   below.
6. A code read directly from the exporter (first 12-digit design). Declined
   after review: see "Why the exporter alone is not a code".

Crypto provider: `ring`. `aws-lc-rs` needs cmake and NASM on Windows.
rustls is built without its `tls12` feature, so TLS 1.2 cannot be
negotiated at all.

## Decision

- Each device has an ECDSA P-256 self-signed certificate (rcgen). Its
  identity is the SHA-256 fingerprint of the certificate DER.
- Every link is TLS 1.3 with mutual authentication. Custom verifiers accept
  only an end-entity certificate whose fingerprint is pinned (normal links)
  or any certificate (pairing links), and always delegate the handshake
  signature to `rustls::crypto::verify_tls13_signature`, so a copied
  certificate without its key fails.
- Normal links can only be built from `Tls::pinned`; pairing mode is
  crate-private and reachable only through `dial_pairing` and
  `PairingListener`, which return a `PairingLink` with no envelope API.
- A `PairingLink` exposes a 32-byte channel binding:
  `export_keying_material(label "EXPORTER-pastevia-pair-v1", no context)`.
  It is equal on both ends only without a man in the middle. PV-08 shows no
  code to users.

### Why the exporter alone is not a code

A man in the middle that plays the server to device A sees A's ClientHello
first. It can then vary its own handshake cheaply, for example the ECDSA
nonce of its CertificateVerify signature or an Ed25519 certificate, and every
variation gives a new exporter. At 10^8 to 10^9 tries per second within A's
5 s deadline, a 12-digit code taken from the exporter would match B's in
roughly 0.05 % to 0.5 % of attempts; a 6-digit one almost always. A hash of
the two fingerprints (the first sketch on the architecture page) is worse:
it can be ground offline with no deadline.

So the comparison code must come from a step the attacker cannot grind:
in PV-09, after the TLS handshake, the initiator commits to a random nonce
(SHA-256), the responder sends its nonce, the initiator reveals, and the
code is derived from the channel binding and both nonces. Each side then
commits before it sees the other's value, so a man in the middle gets one
guess per attempt (1 in 10^6 for 6 digits), which the pairing rate limit
bounds. SPAKE2 (option 4) stays the alternative.

## PV-09 pairing protocol (amendment)

Roles are fixed by the users: one device waits ("arming" binds a pairing
listener), the other connects once. After TLS in pairing mode, with
`B` the channel binding above:

1. I to R `hello { name, commit }`, `commit = SHA-256("pastevia-pair-commit-v1" || B || Ni)`.
2. R to I `nonce { name, nonce: Nr }`.
3. I to R `reveal { nonce: Ni }`; R checks the commit.
4. Both show `code = (first 8 bytes of SHA-256("pastevia-pair-code-v1" || B || Ni || Nr), big-endian) mod 10^6` as six digits.
5. Each user accepts or rejects; each side sends `confirm { accepted }` and
   saves the pin only after both accepted.

Changed on 2026-12-22 (PV-32 N10). The pin used to be saved when the local
user accepted and removed unless both accepted, so a crash or a failed write
in between could leave a peer trusted that never confirmed. Now nothing is
saved until both confirms are in. Before accepting, a side checks that its
list can be written and rejects if it cannot. If the save still fails after
both accepted, that side reports a storage error and trusts nobody, while the
other side may keep the pin; pairing again repairs it.

Frames are a big-endian `u16` length (at most 1024) and strict JSON. The
arming expires after 2 minutes; the exchange must finish within 60 s of
TLS.

A first draft that accepted any number of pairing sessions was broken in
review: R sends `Nr` before the attacker reveals anything, so a man in the
middle that already knows I's code can open session after session to R,
compute each code, and disconnect before the reveal until one matches.
Those sessions show nothing to users, at roughly 200 to 500 tries per
second. The fix, checked by a second reviewer, holds under three
conditions, each with a regression test:

- C1: every step reads exactly one message of the expected type; a
  duplicate, out-of-order, malformed or oversized message aborts.
- C2: an arming that expires is reported as a failed pairing.
- C3: one TLS-completed connection per arming; the listener is dropped
  before the exchange starts, which aborts other handshakes.

Claim as checked: a man in the middle succeeds with probability at most
about 10^-6 per pairing attempt the users start (one arming plus one
connect), and every failed attempt is shown to at least one user as a
failed pairing. k attempts give about k times 10^-6. An interruption may
look like a network glitch to the user.

Rate limit: the single-shot arming is the rate limit, one attempt per user
action. A failure counter across armings would not lower the bound and
would let a LAN attacker lock pairing, so none is built.

Device id: `originDeviceId` is the lowercase hex of the first 16 bytes of
the certificate fingerprint, so an id cannot drift from its certificate. A
normal link refuses an envelope whose id differs from the peer's.

Session resumption is disabled on both sides: a resumed TLS 1.3 handshake
skips the certificate verifier, so a revoked peer could reconnect on an old
ticket. PV-08 left it on; PV-09 found it through the revoke test.

## Required before pairing reaches users (PV-09)

Done in the PV-09 core, not yet reachable from the UI:

- Identity stored in the OS credential store, not regenerated per run.
- Pair request and response messages, the commit-then-reveal comparison
  code above, user confirmation on both devices.
- Rate limit and lifetime on pairing requests (single-shot arming).
- Bind the peer's `originDeviceId` to its pinned fingerprint (derived id).
- Revoke: remove the pin and refuse open links at their next send or
  receive.

## Consequences

- No plaintext path remains in the transport; the PV-07 loopback barrier is
  replaced by "authenticated TLS or no link".
- New dependencies: rustls 0.23, tokio-rustls 0.26, rcgen 0.14, ring 0.17
  (Apache-2.0/MIT/ISC family; compatible with MIT distribution).
- PV-08 has no user-visible code; PV-09 owns the code and its review.
- `Listener::accept` runs TLS handshakes side by side (16 at once); the
  WebSocket step after TLS is sequential, so only a pinned peer can hold it.

## PV-27 relay path (amendment)

- Status: accepted, 2026-12-09. Requirement: FR-10, NFR-01.

Across networks, two devices reach each other through the PV-26 relay. The
relay carries the same `Tls::pinned` session end to end: `dial_stream` and
`accept_stream` run the TLS 1.3 and WebSocket handshakes over any byte
stream, and PV-28 supplies a stream made of relay frames. No new
cryptography and no new dependency: the envelope protocol is TLS 1.3 from
rustls, as on the LAN.

| Threat from the relay                      | Control                                                                                                                  |
| ------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------ |
| Reads payloads                             | Traffic keys come from ECDHE between the two devices; the relay holds no device key and sees only TLS records            |
| Changes a record                           | AEAD check fails; the link ends with an error                                                                            |
| Repeats, drops or reorders records         | The record sequence number is part of the AEAD nonce; the link ends with an error                                        |
| Replays a whole recorded session           | Fresh randoms and ECDHE shares per handshake; no 0-RTT, no resumption; the handshake fails                               |
| Man in the middle with its own certificate | Both sides accept only pinned fingerprints and check the TLS 1.3 signature; both report `Untrusted`                      |
| Long-lived link wears out a key            | New keys per link; rustls sends KeyUpdate before the AEAD confidentiality limit; `refresh_traffic_keys()` is tested safe |

Accepted risks:

- The relay sees record sizes, timing and which devices talk (PV-26).
- A frame the relay drops (NACK 2, a replaced session) ends the link; the
  caller reconnects (PV-28). No store-and-forward.
- Long-term identity keys rotate only by re-pairing.

## PV-28 hybrid transport (amendment)

- Status: accepted, 2026-12-09. Requirement: FR-10.

A send tries the LAN first and falls back to the relay only when the LAN
attempt fails. One message id is made per send and reused on every path,
so the receiver's seen-set drops a copy that arrives twice (LAN ack lost,
then relay).

Links over the relay:

- Each link is an in-memory byte pipe. Every SEND or DELIVER payload starts
  with a 5-byte header: a role byte (0 = dialer, 1 = acceptor) and a 4-byte
  big-endian link id. The PV-27 TLS 1.3 and WebSocket handshakes then run
  over that pipe, unchanged.
- Both devices may dial. A link is keyed by peer, role and link id, so the
  two directions never mix. A device accepts at most 4 links per peer at
  once; a fifth ends the oldest.
- A relay label is not trusted: the inner TLS handshake still checks the
  pinned fingerprint, and a reply that claims another device is dropped.
- The relay session connects only when a relay is set and a device is
  paired. It reconnects with capped backoff, and it restarts after pairing,
  revoking or a settings change.

Accepted risks:

- No flow control: a slow receiver can make a large image fail (NACK 2
  ends the link, the sender retries up to 3 times).
- HELLO lists at most 64 paired devices.

## PV-30 browser path (amendment)

- Status: accepted, 2026-12-15. Requirement: FR-10, NFR-01.

A web browser is a device like the apps. It holds a P-256 identity and runs
the PV-27 link end to end through the relay: rustls with ring, compiled to
WebAssembly, with the same TLS configuration, pinned verifier and envelope
codec as the apps (shared crate `pastevia-proto`). No new cryptography.

- Login: the relay's web listener sends a 32-byte nonce; the browser signs
  `"pastevia-relay-auth-v1" || 0x00 || nonce || origin` with its device key
  (ECDSA P-256, SHA-256). The relay builds the message with its configured
  `-web-origin`, never with a value from the request. A TLS 1.3
  CertificateVerify signs a message that starts with 64 bytes of `0x20`, so
  this login cannot be turned into a handshake signature.
- Pairing: through a one-time relay room with a 24-character pairing
  string and HMAC proofs from both sides, as in the ADR 0002 amendment. The
  desktop is always the responder; a browser is stored as a `web` peer.
- A `web` peer never gets auto sync or images; manual text works as with
  any device. One pairing runs at a time on the desktop: LAN and QR arming
  are refused during a web pairing, and the web pairing fails when the
  relay session it opened the room on ends or is replaced.
- The relay session now connects whenever a relay is set, even with no
  paired device, so a desktop can open a room (this replaces "and a device
  is paired" in the PV-28 amendment).

Accepted risks:

- Whoever controls the files the relay serves controls the web client and
  can read every text and the browser's device key. End-to-end encryption
  protects against a relay that only forwards bytes, not against one whose
  web root was changed. The relay serves the files with a strict Content
  Security Policy, so a change must be made on the relay host itself.
- The browser's device key is plain bytes in WebAssembly memory while the
  page runs and is stored in the browser profile (IndexedDB), not in an OS
  credential store: rustls signs synchronously and WebCrypto only
  asynchronously.
- The login is not bound to the WebSocket's TLS session (browsers expose no
  exporter). A proxy that terminates TLS in front of the web listener has
  every power of the relay, so the web listener must never sit behind one.
