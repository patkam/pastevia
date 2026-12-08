# QR pairing (core and desktop) — Design

Date: 2026-12-08. Protocol and threat analysis: `docs/adr/0002-qr-pairing.md`.
Notion ticket: not yet assigned. Owner decisions (this session): the QR code
carries the fingerprint and a one-time secret; the iPhone scans with the
Camera app and a `pastevia://pair` link; this round covers the core and the
desktop, iOS waits for iOS CI. After the security review the scanning
side asks "Allow" as well, because a link can come from any page or message.

## Goals

1. `transport::pairing`: `QrSecret`, the `proof`/`ready` messages,
   `connect_qr`, and `wait` taking an optional secret. `Confirm::confirm`
   receives `Option<Code>` (`None` on the QR path).
2. `pair_link`: build and strictly parse
   `pastevia://pair?v=1&h=…&p=…&f=…&s=…` (IPv4 only, 1–4 hosts, 64-hex
   fingerprint and secret, no other keys).
3. `PairingSession`: `start_wait` takes the LAN hosts, creates a secret and
   keeps the link while waiting; new status `approve { peer }` answered with
   the existing `pairing_answer` on both devices; `start_link` pairs from a
   link, trying the hosts in order.
4. Commands: `pairing_qr` (the QR modules of the current link, or nothing
   when not waiting) and `pairing_link(link)`, each with its own permission.
5. Desktop UI: the waiting view shows the QR code and "Scan with the iPhone
   camera"; the approve view asks "Allow `<name>` to pair?".
6. LAN hosts: private, non-loopback IPv4 addresses of the machine
   (`if-addrs`), at most four.

## Non-goals

- iOS URL scheme and link handling (needs iOS CI).
- Changing the six-digit code path.

## Verification

Unit and loopback tests for the QR path: honest pairing pins both, wrong
fingerprint aborts before any message, wrong secret aborts, `proof` without
an armed secret aborts, `R` reject pins neither, link round trip and
rejection of malformed links, approve status and UI. Two-device and iPhone
runs are **not verified** in this round.
