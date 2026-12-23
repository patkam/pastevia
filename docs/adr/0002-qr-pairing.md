# ADR 0002 — QR code pairing

- Status: accepted, 2026-12-08 (owner decision after the PV-22 device run).
  Proposed in PV-22 as an address-only QR code; changed to carry the
  certificate fingerprint and a one-time secret.
- Requirement: FR-03 (pairing confirmed on both devices), FR-08 (mobile)
- Amends ADR 0001 (PV-09 pairing protocol): adds a second way to finish a
  pairing session. The code comparison of PV-09 is unchanged.

## Context

On iOS Pastevia has no mDNS (no multicast entitlement on a free Apple ID).
To pair, the iPhone user types the computer's LAN address and port, compares
a six-digit code on both screens and accepts on both. The owner reported
pairing as "too many steps".

## Decision

When a device presses "Wait for device", it also shows a QR code:

```text
pastevia://pair?v=1&h=<IPv4>[,<IPv4>…]&p=<port>&f=<64 hex>&s=<64 hex>
```

- `h`: up to four private LAN IPv4 addresses of the waiting device.
- `p`: the pairing port.
- `f`: SHA-256 fingerprint of the waiting device's certificate.
- `s`: a 32-byte secret from the system random generator, new for every
  arming, kept only in memory and dropped when the arming ends. It is not
  zeroized, and while the code is shown it also lives in the web view (the
  QR modules), inside the same trust boundary as the app's IPC.

A link is refused unless every `h` is a private IPv4 address.

The scanning device (initiator `I`) dials the address in pairing mode and
then:

1. Aborts unless the responder's certificate fingerprint equals `f`, before
   any pairing message (its own certificate went out in the TLS handshake).
   TLS 1.3 has already checked that the responder holds the matching
   private key. On a mismatch it tries the next address in `h`.
2. Sends `proof { name, mac }`,
   `mac = HMAC-SHA256(key = s, "pastevia-pair-qr-v1" || B)`, where `B` is the
   PV-08 channel binding (TLS exporter) of this connection.
3. The responder `R` checks `mac` in constant time (`ring::hmac::verify`).
   A wrong `mac`, or a `proof` when the arming has no secret, aborts with a
   protocol error.
4. `R` replies `ready { name }`.
5. Both users are asked "Allow `<name>` to pair with this device?" with no
   code. `I` asks too, because a `pastevia://pair` link can come from any
   web page or message, not only from a scan.
6. The PV-09 `confirm` exchange runs unchanged: each side pins the peer
   before it sends `confirm`, and removes the pin unless both accepted.

A responder still accepts a PV-09 `hello` as the first message, so two
computers keep pairing with the code.

## Why this holds

| Threat                                                                                          | Control                                                                                                                                                                                                                                                     |
| ----------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| MITM between `I` and `R`                                                                        | `I` checks `f` before any pairing message. A MITM cannot present `R`'s certificate without `R`'s key, so the TLS session is end to end.                                                                                                                     |
| Device on the LAN that has not seen the QR code                                                 | It cannot compute `mac` without `s`; `R` aborts. The single-shot arming (PV-09 C3) means the user sees one failed pairing, as with any failed attempt today.                                                                                                |
| Replay of a `proof`                                                                             | `mac` is bound to `B`, which differs on every TLS connection.                                                                                                                                                                                               |
| A crafted link (web page, message) that points `I` at an attacker's device                      | `I`'s user must allow the named device; hosts must be private IPv4. Without the prompt, opening a link would pin the attacker silently (found in review).                                                                                                   |
| Someone who sees the QR code (over the shoulder, screen share, screenshot) within its 2 minutes | They can connect first and pick any name, including the name of the expected phone. `R`'s user cannot tell them apart. Residual risk: show the code only to people in the room.                                                                             |
| A LAN attacker that dials first with a PV-09 `hello` while the QR code is shown                 | `R` shows a six-digit code instead of "Allow". The user who scanned sees no code on the phone and should reject. Residual risk; the UI says to reject a code the other device does not show. A separate QR-only arming that refuses `hello` would close it. |
| Cancel on `I` while the exchange runs                                                           | `I` pins only after its user allows, and a stale or cancelled session never allows (regression test `qr_link_scanner_cancel_pins_nothing`).                                                                                                                 |
| Secret leak                                                                                     | `s` is never logged or saved; `QrSecret` and `QrImage` `Debug` hide it; errors carry fixed labels only.                                                                                                                                                     |

The PV-09 bound (about 10^-6 per attempt for the code path) is unchanged.
On the QR path a MITM has no guess to make; an attacker without `s` has a
2^-256 chance per attempt.

## Scanning on iOS

The iPhone Camera app opens the `pastevia://pair` link, and the app hands it
to the core. Registering the URL scheme and receiving the link on iOS is later
work. GitHub billing blocked iOS CI when this was decided; it runs again since
2026-12-23.
The link parser and `PairingSession::start_link` ship first, with their tests.

The Tauri command `pairing_link` was removed on 2026-12-22 (PV-32, N16),
because no screen called it and every allowed command is attack surface. The
iOS work adds it back together with its caller.

## Amendment (PV-30): pairing a web browser through a relay room

A web browser pairs with the desktop through a relay room
(`docs/superpowers/specs/2026-12-14-pv-30-web-client-design.md`). That path
does not reuse the PV-09 or QR exchange above:

- The desktop runs a separate room responder. Its first and only acceptable
  message is `roomProof`. A `hello`, a QR `proof`, or any other message ends
  the pairing as a failure before the desktop sends any byte. The room path
  never shows a six-digit code, so the `hello` fallback allowed on the QR
  path above is not available there.
- Both sides prove the secret. The browser sends
  `proof_I = HMAC-SHA256(s, "pastevia-pair-relay-v1-I" || B || fp_I || fp_R || R)`,
  and the desktop answers only after it checks that proof, with
  `proof_R` under the label `pastevia-pair-relay-v1-R`.
- The inputs are fixed-length. `s` is the 10-byte room secret. `B` is
  `export_keying_material(32, "EXPORTER-pastevia-pair-v1", no context)` of
  the pairing-mode TLS connection carried in the room link. `fp_I` and
  `fp_R` are the raw 32-byte SHA-256 of each certificate's DER. `R` is the
  8 upper-case ASCII bytes of the room code.
- The desktop keeps the browser's pin pending until both sides confirm, and
  has a hard 2-minute deadline of its own.

## Not decided here

- Keeping a scanned address across restarts (PV-34).
- QR codes shown by the phone for a computer to scan.
