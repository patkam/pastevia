# PV-15 — Windows MVP release (design)

Date: 2026-12-03. Size: small change (short design).

## Intent

Notion PV-15 (P0, NFR-04/05): installer, checksum, README, LICENSE,
SECURITY, dependency audit. Acceptance: install and uninstall work, the
security gate passes, the public name is checked before release, real test
results and limits are recorded. The why: ship a Windows MVP that a user can
install without opening their PC to the LAN on Public networks (the gap
PV-14 left open).

## Scope decided with the user

- Local release only (user, 2026-12-03): build the installer, checksum and
  evidence on this PC. No git tag, no GitHub Release, nothing published.
- Approach A (user, 2026-12-03): NSIS installer, per-machine, with install
  hooks that add Windows Firewall rules scoped to the Private profile and
  remove them on uninstall.

## Goals

- `src-core/tauri.conf.json`: `bundle.targets: ["nsis"]`,
  `bundle.windows.nsis.installMode: "perMachine"`,
  `bundle.windows.nsis.installerHooks: "windows/hooks.nsh"`.
- `src-core/windows/hooks.nsh`:
  - `NSIS_HOOK_POSTINSTALL` adds three inbound allow rules with
    `netsh advfirewall firewall add rule`, each bound to
    `$INSTDIR\${MAINBINARYNAME}.exe` and `profile=private`: TCP 47321
    (sync), TCP 47322 (pairing), UDP 5353 (mDNS).
  - `NSIS_HOOK_PREUNINSTALL` deletes the same rules by name.
- A Rust regression test reads `windows/hooks.nsh` and asserts the TCP ports
  equal `discovery::DEFAULT_PORT` and `pairing_session::PAIR_PORT`, and that
  every add rule says `profile=private`.
- Set a Content Security Policy in `app.security.csp` (today `null`) that
  allows only the app's own assets and Tauri IPC.
- `SHA256SUMS.txt` next to the built installer, made with `Get-FileHash`.
- Docs: README status and install section (and the duplicated
  cargo-llvm-cov line removed); SECURITY supported-version line; LICENSE
  checked as-is (MIT, 2026).
- Dependency audit: `pnpm audit` and `cargo audit` (installing
  `cargo-audit` needs the user's yes first).
- Name check: search for "Pastevia" on GitHub, winget and Microsoft Store;
  record what was found.
- `docs/verification/PV-15.md`: install, firewall rules present and
  Private-only, app runs, uninstall, rules gone; gates; audit; checksum;
  name check; limits.

## Non-goals

- No code signing (no certificate): SmartScreen warns; recorded as a limit.
- No MSI, no auto-update, no publishing, no version bump past 0.1.0.
- No change to how the app binds its ports.

## Anti-goals

- A firewall rule that allows Public networks or every port.
- Claiming macOS, Linux or second-machine results.

## Approaches

- **A — NSIS per-machine with firewall hooks (picked).** One UAC prompt at
  install; rules are exact (program + port + Private). Hooks cannot be unit
  tested, so install/uninstall is checked for real on this PC.
- B — NSIS current-user, no rules. Least code, no admin; relies on the
  Windows prompt, which makes an all-port rule and can be set to Public.
  Rejected: it is the gap PV-14 handed over.
- Dropped: MSI with the WiX firewall extension; heavier, no gain over A.

## Left to the builder

- Exact CSP string (must keep the UI working in `pnpm tauri build` output).
- Rule names (one stable prefix, e.g. `Pastevia`).
- Whether a Windows prompt still appears on first listen; record what
  actually happens.
