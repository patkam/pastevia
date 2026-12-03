# Windows MVP hardening after PV-15 (design)

Date: 2026-12-03. Size: small change (short design).

## Intent

Close three gaps found while releasing PV-15 (`docs/verification/PV-15.md`,
known limits and deferred review minors), all fixable and testable on this
one Windows PC:

1. A second launch runs a second copy that cannot bind TCP 47321 and shows
   the receiver as unavailable (seen during the PV-15 install test).
2. `src-core/windows/hooks.nsh` ignores the exit code of `netsh`: a failed
   rule leaves a "successful" install with no firewall rule.
3. README does not say that a `SHA256SUMS.txt` shipped beside the installer
   detects corruption, not tampering.

## Decided with the user (2026-12-03)

- Single instance with `tauri-plugin-single-instance` (approach A). A second
  launch exits and the running copy shows its main window (`show_main`).
- A failed `netsh ... add rule` shows a warning and the install continues;
  a silent install (`/S`) skips the dialog.

## Goals

- `tauri-plugin-single-instance` registered as the first plugin in `run()`;
  its callback calls `show_main`.
- In the post-install hook, after each `add rule`: `Pop $0`; if `$0` is not
  `0`, `MessageBox MB_ICONEXCLAMATION|MB_OK ... /SD IDOK` naming the rule
  and the port the user must allow by hand.
- Tests: the hook pops and checks the exit code after every add rule; the
  single-instance plugin is registered before any other plugin or setup.
- Real check: start the built app twice; the second process exits and one
  process remains with its window shown.
- README: one line on what the checksum does and does not protect against.

## Non-goals

- No uninstall dialog for a failed delete (nothing left to protect).
- No deep links, no argument passing between instances.

## Approaches

- **A — `tauri-plugin-single-instance` (picked).** Official Tauri 2 plugin,
  about three lines; one new dependency.
- B — own Win32 named mutex plus an event to wake the first copy. No new
  dependency, but 40–60 lines of unsafe and cross-process code. Rejected:
  more risk for the same behaviour.

## Left to the builder

- Exact warning text (Thai, names the port).
- How the source-order test finds `run()`'s builder chain.
