# ADR 0002 — QR code to reach the waiting device

- Status: proposed (PV-22), 2026-12-08. Not built.
- Requirement: FR-03 (pairing confirmed on both devices), FR-08 (mobile)

## Context

On iOS Pastevia has no mDNS: the multicast entitlement is not available to a
free Apple ID (PV-21). To pair, the iPhone user reads the computer's LAN
address and types it, with the port. Typing an IPv4 address and a port on a
phone is slow and easy to get wrong, and the address is lost when the app
closes (PV-34).

## Proposal

When a device presses "Wait for device", it also shows a QR code. The code
carries only how to reach it:

```text
pastevia://pair?host=<LAN IPv4 address>&port=47322
```

The iPhone scans it in the Add device view. That fills the address and port
and starts the existing PV-09 pairing to that address. Nothing else changes.

## What the QR code does not do

- It adds no trust. The PV-09 exchange stays as it is: TLS in pairing mode,
  commit-then-reveal, the six-digit code shown on both screens and accepted
  by both users. A swapped or photographed QR code leads at most to a
  pairing attempt that the users see and can reject.
- It carries no key, fingerprint, nonce or secret. Putting the certificate
  fingerprint in the code would let a scanner skip the comparison, which is
  a change to the trust model and needs its own review (open question 2).
- It is shown only while the device is armed and is hidden when arming ends.

## Cost on iOS

- Camera access: `NSCameraUsageDescription` in `Info.plist`, and a camera
  prompt on the first scan. If the user denies it, typing the address stays
  available.
- A scanner: AVFoundation (`AVCaptureMetadataOutput` with `.qr`) in the
  Swift plugin, or a Tauri barcode scanner plugin. Either is new native code
  that only a device run can test.
- The desktop needs a QR encoder for the web view, either a small JavaScript
  dependency or a Rust crate that returns an SVG.
- No new entitlement, so the free Apple ID install is not affected.

## Open questions for the owner

1. Which way first: the computer shows and the iPhone scans (the case that
   hurts today), or both directions?
2. Should the code ever carry the certificate fingerprint to shorten
   pairing? This proposal says no.
3. Should a scanned address be kept across restarts? That is PV-34's
   question and would be answered there.
4. JavaScript or Rust for the desktop encoder, given the dependency policy.

## Decision

None yet. If the owner accepts, a ticket is created with these answers and
this ADR moves to accepted.
