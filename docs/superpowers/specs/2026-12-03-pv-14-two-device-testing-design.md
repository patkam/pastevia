# PV-14 — Two-device Windows testing (design)

Date: 2026-12-03. Size: small change (short design).

## Intent

Notion PV-14 (P0, NFR-01/02/03): test firewall, disconnect, simultaneous
copy, malformed payload, replay and latency. Acceptance: a real test report,
no plaintext or secret in logs, p95 measured, real results and limits
recorded. The why: the MVP release (PV-15) needs evidence that the LAN sync
is safe and fast enough, not a claim.

## Constraint that shapes everything

Only one Windows PC is available (user, 2026-12-03). Every check that needs
two machines or a real network adapter (firewall, LAN latency, two-device
capture) is written up as **not verified**, with a manual procedure for
later. PV-14 therefore cannot be marked Done in Notion from this work alone.

## Goals

- Measure send latency on the real stack (pinned TLS + WebSocket + `greet` +
  `clipboard.sync` + ACK, a fresh link per send, as the app does) for a 1 KB
  text on loopback, report p50/p95/max, and assert p95 < 500 ms.
- Add the missing real-network tests: disconnect and recover; both devices
  sending to each other at the same time.
- Guard against logging clipboard text: a regression test that fails when
  non-test Rust code uses `println!`, `eprintln!`, `print!` or `dbg!`.
- Write `docs/verification/PV-14.md`: one table, scenario → evidence →
  result, citing the existing tests for replay, malformed payload, oversize
  and plaintext on the wire, plus the manual firewall and two-device steps.

## Non-goals

- No new product behaviour, no logging framework, no bench binary.
- No convergence fix for simultaneous copies (PV-12 known limit stays).

## Anti-goals

- Any claim of two-device, LAN or firewall results that were not run.
- A latency figure presented without saying it is loopback.

## Approaches

- **A. One-machine tests + report (picked by user).** Smallest change that
  covers every scenario it can and records the rest honestly.
- B. A plus a listen/dial bench binary for a future two-device run. Rejected:
  needs cross-machine pairing over a CLI, a large new piece for a run that
  cannot happen now (YAGNI).
- C. A VM or Windows Sandbox as the second device. Rejected: Windows 11 Home
  has neither Hyper-V nor Sandbox; WSL is Linux and does not count as Windows.

## Design

- Latency test in `src-core/src/sync.rs` tests: one receiver via `serve`,
  200 sequential `send_to` calls with a 1024-byte ASCII text, durations
  sorted, p95 = the value at index `ceil(0.95 * n) - 1`. Prints the figures
  (test-only output) and asserts p95 < 500 ms.
- Disconnect test: send succeeds; abort the receiver; next send fails before
  the frame (`sent: false`, "device offline"); restart `serve` on the same
  port; next send succeeds.
- Simultaneous test: two devices, each serving and paired with the other;
  both `send_to` run together (`tokio::join!`); both succeed and each inbox
  holds the other's text exactly once.
- Log guard: a unit test reads every `src/**/*.rs`, keeps the text before
  the first `#[cfg(test)]`, and fails naming the file if any print macro is
  found. `src-app` is checked once by grep for `console.` and the result
  recorded in the report.

## Left to the builder

- Exact placement of the log-guard test and helper reuse within `sync.rs`
  tests.
