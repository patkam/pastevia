# PV-10 — Encrypted LAN channel (design)

Date: 2026-12-02. Size: a small change. Follows ADR 0001 and PV-08/PV-09.

## Intent

NFR-01: every LAN link is encrypted and authenticated. Notion PV-10 asks to
check peer identity, TLS pinning and fail closed, with three acceptance
criteria: a packet capture shows no plaintext; a certificate mismatch is
refused; real results and limits are recorded.

PV-08 and PV-09 already built mutual TLS 1.3 with pinned fingerprints, no
plaintext path, and revoke. Certificate mismatch already has tests
(`pinned_client_refuses_other_server`, `unknown_client_is_untrusted_on_both_sides`,
`cert_without_its_key_is_refused`, `pinned_verifier_accepts_only_listed`).
Two gaps remain:

- No test looks at the bytes on the wire. `recording_proxy` in `ws.rs`
  records only the client side and nothing checks it for plaintext.
- `run_sender` retries after `Untrusted` until `GaveUp` (PV-08 limit), so a
  refused peer is dialled up to eight times instead of failing closed.

## Goals

- A test that records both directions of a real TLS link carrying one
  `clipboard.sync`, and fails if the clipboard text, the type name
  `clipboard.sync`, or either device id appears in the recorded bytes. The
  test also checks that the same envelope, encoded without TLS, does contain
  those strings, so the search itself can find them.
- `run_sender` returns `Untrusted` at once when a dial or a session ends in
  `Untrusted`, with no further dial.
- `docs/verification/PV-10.md`: acceptance table, gates, the manual `pktmon`
  procedure for two Windows devices, limits.

## Non-goals

- No UI or Tauri change. Clipboard sync over the network is not wired into
  the app yet.
- No new dependency, no change to TLS settings.

## Constraints

- The app today sends only pairing traffic over the LAN (port 47322). A
  manual two-device capture can therefore show only the pairing exchange as
  TLS; clipboard text cannot be captured on a real network until sync is
  wired. The verification file states this, and marks the manual capture
  **not verified** until the user runs it and reports the result.
- Windows only; nothing is claimed for other platforms.

## Approaches

- A: in-process capture test and fail-closed sender only.
- B (picked by the user): A plus a written `pktmon` procedure for a real
  two-device capture, reported as not verified until the user runs it.
  Reason: the criterion says "packet capture"; an in-process proxy is strong
  evidence but is not a capture from a network adapter.

## Builder's calls

- Extend `recording_proxy` to record both directions (my call); the replay
  test keeps using the client side.
- Only `Untrusted` stops the sender. `Timeout`, `Closed`, `Io`,
  `Unexpected` keep the existing backoff (my call: they are not identity
  failures).

## Amendment after the final review

WebSocket client frames are masked (RFC 6455), so the needle search cannot
show that the client side is encrypted, and the plaintext control above only
shows the JSON holds the strings. The capture test now also checks that every
captured byte in both directions parses as TLS records; that check is the
evidence for the criterion.
