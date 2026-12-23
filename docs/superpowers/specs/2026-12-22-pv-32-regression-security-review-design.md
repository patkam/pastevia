# PV-32 — Cross-platform regression and security review (design)

Date: 2026-12-22. Size: project. Base: `9082e27`.

## Intent

Notion PV-32 (P0, NFR-01, NFR-05) is the gate before a stable release. It asks
for a pass/fail report per platform across OS, network, security,
accessibility and performance, no major blocker before stable, and real
results with real limits.

The need is concrete: the last green CI run on all four workflows is
`1ab695e` (2026-12-08). Later runs that were checked did not start because of
a GitHub billing block. Mobile auto sync, received history, QR pairing and
PV-23 to PV-31d therefore have no CI result on macOS, Linux or iOS.

## Constraints

- The owner chose local testing first (2026-12-22). CI is not part of this
  design.
- Hardware: one Windows 11 PC, its WSL2 Ubuntu 24.04, the Android emulator
  (AVD `Galaxy_Tab_A11`), Chrome and Edge. No Mac and no second PC.
- macOS and iOS cannot be built or run here.

## Goals

- `docs/verification/PV-32.md`: one row per platform and area, each
  **Pass**, **Fail** or **Not verified**, with the command and the result read.
- Every security acceptance criterion and release gate on the Notion page
  "04 — Security & Privacy" mapped to evidence, or listed as a gap.
- Every blocker found is fixed with a regression test, or named as open.
- A stable verdict per platform.

## Non-goals

- New features, refactoring, protocol changes, flow control.
- Changing CI workflows. The report lists what CI does not cover: the Go
  relay, the WASM and web client, and `cargo audit`.
- Penetration testing of third-party services or certification.

## Anti-goals

- A platform marked Pass from another platform's result.
- WSL2 called desktop Linux, the emulator called a phone, or loopback called a
  LAN.
- An old result presented as a result for the current code.

## Approaches

- **A. Run everything this PC can run, review security, fix blockers (picked
  by the owner).** Real evidence now; macOS and iOS stay Not verified.
- B. A plus macOS and iOS through CI. Needs the billing block removed and
  permission to push a branch. It can follow later and fill the empty rows.
- C. Collect the existing reports only. Fast, but proves nothing about code
  written after 2026-12-08.

## Design

### 1. Platform runs

| Platform     | Runs                                                                                                                                                   |
| ------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Windows 11   | All commands in `AGENTS.md`; the ignored real-system tests; NSIS build; the release app opened by hand                                                 |
| Linux (WSL2) | A separate clone inside WSL: fmt, clippy, test, coverage; ignored tests through `.github/scripts/linux-session.sh` for x11, sway and weston; deb build |
| Android      | Debug APK for `x86_64`; `connectedX86_64DebugAndroidTest`; app start and one text each way with the PC                                                 |
| Web client   | WASM browser tests; `build:web`; pairing and one text each way in Chrome through a local relay                                                         |
| Relay        | gofmt, vet, test with coverage; race detector in WSL2; the ignored tests that run the Rust client through the real relay                               |
| macOS, iOS   | Nothing. **Not verified**, with the exact workflows to run later                                                                                       |

### 2. Network

- `pv18_peer` between Windows and WSL2 in both directions on current code.
- Relay path: `through_go_relay` and `largest_file_through_go_relay`.
- LAN failure and fallback: the existing disconnect and hybrid tests.
- Two real PCs and a real phone: a short owner checklist. Rows stay Not
  verified until the owner reports results.

### 3. Security

- Threat table: each threat in ADR 0001 to 0003 and each Notion criterion, its
  control, and the test that proves it. The test is run, not only cited.
- A fresh reviewer reads the product code changed since `1ab695e`, split into
  pairing and transport, received data (HTML, files, images, history), and
  relay with web client. The reviewer gets the threat model, not our
  conclusions. Each finding is reproduced before it counts.
- Configuration: Tauri permissions and CSP, Android manifest, relay web
  headers, secrets in the repository and its history.
- Dependencies: `cargo audit`, `pnpm audit` and `govulncheck`. Each finding is
  traced to the platform it ships on and to whether our code reaches it. The
  first run gave 9 `cargo audit` warnings and 2 moderate `pnpm audit` findings
  in `minimatch`, reached through `shadcn`.

### 4. Accessibility

- Main tasks by keyboard only in the running UI: pair, send, copy a received
  item, pause, revoke, change settings. Focus must stay visible.
- An `axe-core` scan of each view, light and dark, Thai and English, for the
  app UI and the web client. It is loaded for the scan only and is not added
  as a dependency.
- Contrast is part of the scan. Text at 200 % zoom must not hide a control.
- Screen readers are not run. The report says so.

### 5. Performance

| Measure                           | Limit                                |
| --------------------------------- | ------------------------------------ |
| 1 KiB text, send to ACK, p95      | Under 500 ms (NFR-02), release build |
| 25 MiB file, loopback and relay   | Completes; time compared with PV-31c |
| Idle CPU of the clipboard watcher | The existing `idle_uses_no_cpu` test |
| Installer size, app start, memory | Recorded only; no limit is defined   |

### 6. What is a blocker

A finding blocks stable when it is one of these, on a supported path:

1. The app does not build, start, pair or sync text.
2. Clipboard content or keys leak, or user data is lost.
3. A vulnerability an attacker in the threat model can use.
4. A main task cannot be done with the keyboard.
5. A gate in `AGENTS.md` fails for a reason other than the machine.

Blockers are fixed here, test first. A fix that needs a protocol change or a
new design stops and goes to the owner. Other findings are listed in the report
as proposed tickets; none is created in Notion without the owner's yes.

### 7. Verdict

Each platform gets **Ready**, **Blocked** or **Not verified**. A platform with
any Not verified row in build, start, pair or sync cannot be Ready. PV-32 is
not Done while macOS, iOS or two-device results are missing, unless the owner
narrows the release to fewer platforms.

## Safety of the runs

- The ignored Windows tests overwrite the clipboard. The credential test uses
  its own entry, `pastevia/test-identity`, not the app's. They run only with
  the owner's approval.
- Two tools are missing and need a download: `cargo-llvm-cov` in WSL2 and
  `govulncheck` on Windows. Approval of this design covers both, from
  crates.io and the Go module proxy.
- Tests that need the owner at the screen (`clipboard_round_trip`,
  `copied_file_is_saved_with_the_dialog`) are run together, at an agreed time.
- WSL work uses its own clone and target directory.
- No commit or push without the owner's yes.

## Left to the builder

- Order of runs and which run side by side without overloading the PC.
- The tool that drives the UI for the keyboard and `axe-core` checks.
- Layout of the report beyond the platform and area table.
