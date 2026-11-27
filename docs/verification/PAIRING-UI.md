# Pairing UI verification

Date: 2026-11-27. Machine: Windows 11 Home 10.0.26300. Branch: `pairing-ui`
from `cb2ffa4`. Follows PV-09 (core only); this task wires it into the app.

## What was built

- `src-core/src/pairing_session.rs`: `PairingSession`, one pairing at a time,
  with a `Status` the UI polls (`idle`, `waiting`, `connecting`, `code`,
  `confirming`, `paired`, `failed`). `PAIR_PORT = 47322`. Cancel aborts only
  before a code exists; with a code on screen it answers "no" through the
  core; once the user has answered it is refused. Re-arming right after a
  cancel waits for the old task to release the port.
- `src-core/src/commands.rs`: `load_trust` (identity from the store, then
  `peers.json`; a failure is its fixed label, nothing is regenerated),
  `pairing_ip` (IPv4 only), `list_paired_from` (derived id and name, never
  the fingerprint), `revoke_from`, `display_name` (`COMPUTERNAME`, trimmed,
  64 characters, else "Pastevia").
- `src-core/src/lib.rs`: loads the trust at start-up from the Windows
  Credential Manager and app data; discovery announces the
  fingerprint-derived id (the old stored id only when the identity cannot
  load); seven new commands.
- `src-core/build.rs`, `capabilities/default.json`: one permission per new
  command; still no `core:` permission.
- `src-app/Pairing.tsx` (`usePairing`, `PairingPanel`, `PairedList`) and
  `src-app/App.tsx`: "รออุปกรณ์", a "จับคู่" button on each IPv4 device row,
  the code as a large `<output>` with "ตรงกัน" / "ไม่ตรง", waiting and
  cancel, failure messages in Thai, and the paired list with
  "ยกเลิกการจับคู่". The UI polls `pairing_status` every 300 ms only while a
  pairing runs.

## Gates

| Command                                     | Result                                                                         |
| ------------------------------------------- | ------------------------------------------------------------------------------ |
| `pnpm lint`                                 | 50 files, no errors                                                            |
| `pnpm test`                                 | 38 passed; lines 100 %, branches 96.36 %, functions 97.5 %                     |
| `pnpm build`                                | built                                                                          |
| `cargo fmt --check`                         | clean                                                                          |
| `cargo clippy --all-targets -- -D warnings` | clean                                                                          |
| `cargo test --lib`                          | 155 passed, 9 ignored                                                          |
| `cargo cov`                                 | lines 97.72 % (gate 95 %); `pairing_session.rs` 98.61 %, `commands.rs` 98.58 % |

Evidence by test:

- Pairing end to end through two sessions on loopback: `pairs_end_to_end`,
  `reject_ends_failed_and_unpinned`.
- Cancel: `cancel_while_waiting`, `cancel_while_code_rejects` (peer sees
  a rejection, nothing pinned), `cancel_in_confirming_is_refused`,
  `start_after_final_state_is_allowed` (failed intermittently until re-arm
  waited for the cancelled task).
- Port and double start: `port_in_use_fails_visibly`,
  `second_start_is_refused`.
- Command logic: `load_trust_*`, `pairing_ip_*`,
  `list_paired_hides_fingerprints`, `revoke_*`, `display_name_rules`,
  `capability_grants_only_app_commands`.
- UI: the `pairing` tests in `App.test.tsx` (code, accept, reject, IPv6
  rows, every failure label, cancel, disabled buttons, polling stops at a
  final state and on unmount, a failed poll keeps the state, the peer name
  shown as text, list and revoke, pairing unavailable).

## Final review

A fresh reviewer returned "with fixes": no Critical findings, two Important
findings, both fixed with a test that failed first.

- A task from a cancelled pairing could still write the status after a new
  pairing began, leaving the session stuck on a code with no way to answer
  until the app restarted. Each start and abort now bumps a generation, and
  a task writes the status only while its generation is current
  (`stale_task_cannot_overwrite_a_new_pairing`; removing the guard makes it
  fail).
- When the identity or `peers.json` could not be loaded, the UI showed an
  empty paired list and enabled the pairing buttons. It now shows the
  reason at start-up and disables them ("says at start-up when pairing is
  unavailable and disables it").

Six minor findings are deferred (state after a webview reload, a double
click alert, stale command alerts, control and bidi characters in peer
names, a UI double-click test, the bind-gap cancel now covered by the
generation guard).

## Not verified

- Manual pairing of two real Windows machines on one LAN: **not run**. Steps:
  start the app on both; on device B press "รออุปกรณ์"; on device A press
  "จับคู่" on B's row; check both show the same six digits; press
  "ตรงกัน" on both; check "จับคู่กับ … แล้ว" and the paired list on both;
  press "ยกเลิกการจับคู่" and check the entry disappears.
- The Windows firewall prompt for port 47322 was not seen.
- The app was not launched in this session (start-up wiring is checked by
  compilation and clippy only; `lib.rs` is excluded from coverage).

## Known limits

- Nothing syncs over a pairing yet; no sync listener runs.
- IPv4 only for pairing; IPv6 rows have no "จับคู่" button.
- Port 47322 must be free and allowed through the firewall.
- The code may appear up to 300 ms after the core has it.
- All PV-09 limits still apply (see `docs/verification/PV-09.md`).
