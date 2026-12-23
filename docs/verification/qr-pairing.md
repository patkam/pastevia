# QR pairing (core and desktop) — verification

Date: 2026-12-08. Branch `qr-pairing`. Design: `docs/adr/0002-qr-pairing.md`,
`docs/superpowers/specs/2026-12-08-qr-pairing-design.md`.

## Gates run on Windows (owner's PC)

| Gate                                                               | Result                                                                                            |
| ------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------- |
| `pnpm lint`                                                        | pass, 108 files                                                                                   |
| `pnpm test`                                                        | 116 passed; lines 99.65 %, branches 99.37 %                                                       |
| `pnpm build`                                                       | pass                                                                                              |
| `cargo fmt --check`                                                | pass                                                                                              |
| `cargo clippy --all-targets -- -D warnings`                        | pass                                                                                              |
| `cargo test`                                                       | 331 passed, 0 failed, 12 ignored                                                                  |
| `cargo cov`                                                        | lines 97.44 %; `pair_link.rs` 100 %, `pairing_session.rs` 98.90 %, `transport/pairing.rs` 98.76 % |
| `cargo clippy --target aarch64-linux-android --lib -- -D warnings` | pass                                                                                              |

Loopback tests cover: QR pairing pins both sides with no code shown, a wrong
fingerprint stops before any message, a wrong secret and a `proof` without
an armed secret are refused with nothing pinned, a denial pins neither, the
six-digit path still works on a QR arming, the link tries the next host,
strict link parsing, and the QR image shape.

## Security review

A read-only review by a separate agent ran before the first commit. Findings
and outcome:

- H1, fixed: a crafted `pastevia://pair` link paired the scanning side with
  no prompt. The scanning side now asks "Allow" too, and every host in a
  link must be a private IPv4 address.
- M1, fixed: cancelling on the scanning side during the exchange could leave
  a pin. The scanning side pins only after its user allows, and a cancelled
  session never allows (`qr_link_scanner_cancel_pins_nothing`).
- L1, fixed: a fingerprint mismatch on one host now tries the next host.
- Nit, fixed: `QrImage` `Debug` prints only its size.
- M2, residual: someone who sees the QR code can connect first under any
  name. Documented in ADR 0002.
- M3, residual: a LAN attacker can dial first with a PV-09 `hello` while the
  QR code is shown; the UI tells the user to reject a code the phone does
  not show. Documented in ADR 0002.

The reviewer was an agent, not an independent human review.

## Owner's run (2026-12-08)

On Windows (`pnpm tauri dev`, `main` at `6392011`), "Wait for device" shows
the QR code and its hint. The iPhone Camera app reads the code and reports
"No usable data found", as expected while no app registers the `pastevia`
scheme. The link text itself was not read back.

## Not verified

- Scanning on a real iPhone: the iOS URL scheme and link handling are not
  built. GitHub billing blocked iOS CI at the time; it runs again since
  2026-12-23.
- Pairing between two real machines.
