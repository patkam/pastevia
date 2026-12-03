# PV-15 Windows MVP Release Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A local, per-machine NSIS installer for Pastevia 0.1.0 that adds
Private-only firewall rules for the app's ports, plus CSP, checksum,
dependency audit, docs and a verification report.

**Architecture:** Tauri bundler config selects NSIS per-machine and points
at `src-core/windows/hooks.nsh`, whose post-install hook adds three
`netsh advfirewall` rules and whose pre-uninstall hook deletes them. A Rust
test in `src-core/src/lib.rs` reads the config and hook file at compile time
and pins ports, profile and CSP. Install/uninstall is checked for real on
this PC.

**Tech Stack:** Tauri 2 bundler (NSIS), Rust tests, PowerShell
(`Get-FileHash`, `Get-NetFirewallRule`), pnpm audit, cargo-audit.

**Spec:** `docs/superpowers/specs/2026-12-03-pv-15-windows-mvp-release-design.md`

## Global Constraints

- Local release only: no git tag, no GitHub Release, nothing published.
- Firewall rules: inbound allow, bound to `$INSTDIR\${MAINBINARYNAME}.exe`,
  `profile=private`, exactly TCP 47321, TCP 47322, UDP 5353.
- Never allow Public networks or every port.
- Version stays 0.1.0. No code signing.
- No commits before phase 7; gates: `pnpm lint`, `pnpm test`, `pnpm build`,
  `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
  `cargo test`, `cargo cov` (≥ 95% lines).
- Installing `cargo-audit` needs the user's yes first.

## Review Focus

- Port constants change later and the hook goes stale: Task 1 test pins the
  hook to `DEFAULT_PORT` and `PAIR_PORT`.
- A rule added without `profile=private`: Task 1 test asserts every
  `add rule` line carries it.
- Uninstall leaves rules behind: Task 1 test asserts each rule name added is
  also deleted; Task 3 checks `Get-NetFirewallRule` after uninstall.
- CSP breaks the UI in the release build (fonts, inline styles, IPC):
  Task 3 runs the installed app and exercises the main window.
- Reinstall over an existing install duplicates rules: Task 3 installs twice
  and counts rules (delete-then-add in the hook keeps one copy).

---

### Task 1: NSIS per-machine config and firewall hooks

**Files:**

- Create: `src-core/windows/hooks.nsh`
- Modify: `src-core/tauri.conf.json` (`bundle`)
- Test: `src-core/src/lib.rs` (new `#[cfg(test)] mod installer_tests`,
  placed before `no_print_tests`)

**Interfaces:**

- Consumes: `discovery::DEFAULT_PORT` (47321), `pairing_session::PAIR_PORT`
  (47322).
- Produces: rule names `Pastevia Sync (TCP)`, `Pastevia Pairing (TCP)`,
  `Pastevia mDNS (UDP)`.

- [ ] **Step 1: Write the failing tests** in `installer_tests`, reading
      `include_str!("../windows/hooks.nsh")` and
      `include_str!("../tauri.conf.json")` (parsed with `serde_json`):
  - `hook_rules_match_app_ports`: the hook text contains
    `localport={DEFAULT_PORT}` on a `protocol=TCP` add line, the same for
    `PAIR_PORT`, and `protocol=UDP localport=5353`.
  - `every_rule_is_private_and_bound_to_the_app`: each line containing
    `add rule` also contains `profile=private`, `dir=in`, `action=allow` and
    `program="$INSTDIR\${MAINBINARYNAME}.exe"`; there are exactly 3.
  - `uninstall_deletes_every_rule`: each `name="..."` on an add line also
    appears on a `delete rule` line inside `NSIS_HOOK_PREUNINSTALL`.
  - `bundle_is_nsis_per_machine_with_hooks`: `bundle.targets == ["nsis"]`,
    `bundle.windows.nsis.installMode == "perMachine"`,
    `bundle.windows.nsis.installerHooks == "windows/hooks.nsh"`.

- [ ] **Step 2: Run** `cargo test --lib installer_tests` in `src-core`.
      Expected: compile error (missing `hooks.nsh`), then FAIL once the file
      exists empty.

- [ ] **Step 3: Write `hooks.nsh`** with macros `NSIS_HOOK_POSTINSTALL` and
      `NSIS_HOOK_PREUNINSTALL`. Post-install: for each rule, first
      `nsExec::Exec` a `netsh advfirewall firewall delete rule name="..."`
      (makes reinstall idempotent), then the `add rule`. Pre-uninstall: the three
      deletes. Update `tauri.conf.json` `bundle` to the values the test pins.

- [ ] **Step 4: Run** `cargo test --lib installer_tests`. Expected: 4 passed.

### Task 2: Content Security Policy

**Files:**

- Modify: `src-core/tauri.conf.json` (`app.security.csp`)
- Test: `src-core/src/lib.rs` (`installer_tests`)

- [ ] **Step 1: Failing test** `csp_is_set_and_strict`: `app.security.csp`
      is a string containing `default-src 'self'` and not containing
      `unsafe-eval` or `*`.
- [ ] **Step 2: Run** `cargo test --lib csp_is_set_and_strict`. Expected:
      FAIL (csp is null).
- [ ] **Step 3: Set** csp to
      `default-src 'self' ipc: http://ipc.localhost; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:`.
      Widen only if the UI fails in Task 3, and record why.
- [ ] **Step 4: Run** the test. Expected: PASS. Then `pnpm tauri dev` and
      confirm the window renders with no CSP errors in the devtools console.

### Task 3: Build, install, uninstall, checksum (manual, on this PC)

**Files:** none in the repo; evidence goes to Task 5's report.

- [ ] **Step 1:** `pnpm tauri build`. Expected: installer at
      `src-core/target/release/bundle/nsis/Pastevia_0.1.0_x64-setup.exe`.
- [ ] **Step 2:** `Get-FileHash -Algorithm SHA256 <installer>`; write
      `<hash>  Pastevia_0.1.0_x64-setup.exe` to `SHA256SUMS.txt` beside it.
- [ ] **Step 3:** The user runs the installer (UAC). Then
      `Get-NetFirewallRule -DisplayName 'Pastevia*' | Get-NetFirewallPortFilter`
      and `... | Select DisplayName,Profile,Direction,Action`. Expected: 3 rules,
      Profile `Private`, ports 47321/TCP, 47322/TCP, 5353/UDP.
- [ ] **Step 4:** Run the installed app; open the main window; note whether
      Windows shows a firewall prompt. Install a second time; expected still 3
      rules.
- [ ] **Step 5:** Uninstall from Settings > Apps. Expected:
      `Get-NetFirewallRule -DisplayName 'Pastevia*'` returns nothing, install
      folder gone.

### Task 4: Dependency audit

- [ ] **Step 1:** `pnpm audit`. Record the summary line.
- [ ] **Step 2:** With the user's yes, `cargo install cargo-audit --locked`,
      then `cargo audit` in `src-core`. Record vulnerabilities and warnings;
      fix any vulnerability with a patch bump, or record why not.

### Task 5: Docs, name check, verification report

**Files:**

- Modify: `README.md`, `SECURITY.md`
- Create: `docs/verification/PV-15.md`

- [ ] **Step 1:** README: replace the PV-01 status line with the MVP state;
      remove the duplicated cargo-llvm-cov line; add an "ติดตั้ง" section
      (installer, checksum check command, SmartScreen note, firewall rules
      Private-only, uninstall removes them).
- [ ] **Step 2:** SECURITY: supported version `0.1.x` (local build, not
      published). LICENSE stays as-is (MIT, 2026); confirm and record.
- [ ] **Step 3:** Search "Pastevia" on GitHub, winget (`winget search
  Pastevia`) and Microsoft Store; record findings.
- [ ] **Step 4:** Write `PV-15.md`: one table, acceptance criterion →
      evidence → result, with every gate's command and result line, Task 3 and 4
      evidence, the checksum, and limits (unsigned, Windows 11 only, one PC,
      dev-build firewall rules from earlier work still present).
- [ ] **Step 5:** `pnpm exec biome format --write` on the changed docs, diff
      them (whitespace only), then `pnpm lint`.
