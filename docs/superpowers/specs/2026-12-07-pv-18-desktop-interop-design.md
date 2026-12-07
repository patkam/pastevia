# PV-18 — Desktop interoperability testing (design)

Date: 2026-12-07. Size: small change (short design).

## Intent

Notion PV-18 (P1, NFR-05): test Windows, macOS and Linux pairwise and in CI
builds. Acceptance: results for every supported pair recorded, with real
results and real limits. The why: PV-32 (cross-platform regression) and any
multi-OS release need evidence of which OS pairs actually talk to each other,
not a claim.

## Constraint that shapes everything

Only one Windows PC, its WSL2 Ubuntu 24.04 (NAT networking) and GitHub
Actions CI are available (owner, 2026-12-07). No Mac, no desktop Linux, no
second Windows PC. GitHub runners cannot reach each other. Every pair that
needs missing hardware is recorded as **not verified**, with a manual
procedure for later.

## Goals

- CI builds on all three desktop OSes: add `.github/workflows/windows.yml`
  with the same gates as `macos.yml`, plus the ignored tests and an NSIS
  bundle uploaded as an artifact.
- A real cross-OS sync run Windows ↔ Linux (WSL2), in both directions, over
  the real stack: pinned TLS, WebSocket, `greet`, `clipboard.sync`, ACK.
- `docs/verification/PV-18.md`: one pair matrix, pair → result → evidence.

## Non-goals

- No product code change.
- No cross-OS pairing-code or mDNS test (pairing is OS-independent Rust; mDNS
  does not cross WSL NAT).
- No tunnel or relay between CI runners.

## Anti-goals

- Any claim of a macOS, desktop Linux or two-PC result that was not run.
- Calling WSL2 a desktop Linux result.

## Approaches

- **A. Windows CI + two-process peer test + report (picked by owner).**
  Uses the same `serve` / `send_to` path as the app, repeatable, small.
- B. A plus a real pairing exchange across processes. Rejected: about twice
  the code to pass a confirmation code between processes, for an
  OS-independent path.
- C. Manual run of the full app on Windows and in WSLg. Rejected: not
  repeatable, evidence is screenshots, mDNS needs a manual IP anyway.

## Design

- One `#[ignore]` test `pv18_peer` in `src-core/src/sync.rs` `net_tests`,
  driven by environment variables:
  - `PV18_ROLE` = `serve` or `send`; `PV18_DIR` = a shared throwaway
    directory (on `/mnt/c/...` from WSL); `PV18_ADDR` = the address to bind
    (`serve`) or dial (`send`).
  - Each side generates a throwaway `Identity`, writes `to_bytes()` to
    `<dir>/<role>.id`, then waits (bounded) for the other side's file and
    pins it as the only peer. These are test keys, never the real key store.
  - `serve`: binds, runs `serve`, waits (bounded) until every text in
    `clipboard::SAMPLES` is in the inbox byte for byte.
  - `send`: sends every `SAMPLES` text with `send_to`; each must return
    `Ok(())`.
  - Missing environment variables: the test fails with a message naming
    them, so a bare `--ignored` run never passes silently. The other
    `--ignored` runs in CI skip it by name.
- Runs: Windows serves and WSL sends; WSL serves and Windows sends.
- Report: pairs Windows↔Windows (two PCs), Windows↔Linux, Windows↔macOS,
  macOS↔Linux, macOS↔macOS, Linux↔Linux; each with result, evidence (CI run
  URL, command, output) or **not verified** and the manual steps.

## Left to the builder

- Wait bounds and the exact env-var error text.
- Whether the Windows firewall needs a one-time Allow for the test binary;
  record what happened.
