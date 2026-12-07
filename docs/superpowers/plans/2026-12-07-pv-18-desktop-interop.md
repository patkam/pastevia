# PV-18 Desktop Interoperability Testing Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Prove which desktop OS pairs sync with each other: Windows CI
builds, a real Windows ↔ WSL2 Linux run in both directions, and a pair
matrix report.

**Architecture:** One environment-driven `#[ignore]` test in `sync.rs`
plays one side of a link (serve or send) in its own process; two processes
on two OSes swap throwaway identities through a shared directory and run
the real `serve` / `send_to` path. A new `windows.yml` mirrors `macos.yml`.

**Tech Stack:** Rust (tokio, rustls via `transport`), GitHub Actions, WSL2
Ubuntu 24.04.

**Spec:** `docs/superpowers/specs/2026-12-07-pv-18-desktop-interop-design.md`

## Global Constraints

- No product code change; the test lives in `src-core/src/sync.rs`
  `net_tests`.
- No comments in code or config files (AGENTS.md); names and tests carry
  the intent.
- Throwaway identities only, in the shared directory, never the key store;
  the directory is deleted after the runs.
- No commits before phase 7; each task closes with
  `.claude/skills/dev/scripts/task-done-checked`.
- WSL2 is not desktop Linux; untested pairs are written **not verified**.

## Review Focus

- A bare `cargo test -- --ignored` run (CI on macOS, Linux, Windows) must
  not pick up `pv18_peer`: every `--ignored` step skips it by name.
- `pv18_peer` with no environment set must fail with a message naming the
  variables, never pass: Task 1 Step 2.
- The other side never shows up: both sides time out with a clear panic
  instead of hanging (bounded waits).
- A text that changes in transit (CRLF to LF, Thai, emoji, empty) must
  fail the serve side: Task 1 mutation control.
- A stale `<role>.id` from an earlier run in the same directory: each run
  uses a fresh directory (Task 3 commands).

---

### Task 1: `pv18_peer` test and CI skips

**Files:**

- Modify: `src-core/src/sync.rs` (`net_tests`, after
  `both_devices_send_at_once`)
- Modify: `.github/workflows/macos.yml` (`cargo test ignored` step)
- Modify: `.github/workflows/linux.yml` (both sway and x11 `--ignored`
  steps; the weston step uses `--exact` and needs no change)

**Interfaces:**

- Consumes: `Identity::generate`, `to_bytes`, `from_bytes`, `serving_at`,
  `send`, `newest`, `Inbox::new(INBOX_CAP)`, `clipboard::SAMPLES` (all
  existing).
- Produces: test `sync::net_tests::pv18_peer`, env `PV18_ROLE`
  (`serve` | `send`), `PV18_DIR`, `PV18_ADDR`.

- [ ] **Step 1: Write the test**

`#[tokio::test] #[ignore = "one side of a cross-OS run; needs PV18_ROLE, PV18_DIR, PV18_ADDR"] async fn pv18_peer()`:

- Read the three variables; any missing →
  `panic!("set PV18_ROLE (serve|send), PV18_DIR and PV18_ADDR")`.
- Other role = the one not given. Generate `me`, write `me.to_bytes()` to
  `<dir>/<role>.id`. Poll every 100 ms for up to 120 s for
  `<dir>/<other>.id`, then `Identity::from_bytes`; timeout →
  `panic!("no {other}.id in {dir}")`.
- `serve`: `serving_at(addr, &me, &other, inbox)`; for each text in
  `SAMPLES`, wait up to 120 s until the inbox holds it (extend `newest`'s
  bound with a local loop, not by changing `newest`); finally
  `assert_eq!(inbox.list().len(), SAMPLES.len())`.
- `send`: for each text in `SAMPLES`,
  `assert_eq!(send(&me, &other, addr, text).await, Ok(()), "{text:?}")`.
  Retry each failed dial for up to 120 s only while the error is
  `"device offline"` (serve may bind after the id swap).
- Print one line per side: `pv18 {role} {addr} ok n={}` (test-only output).

- [ ] **Step 2: Run with no environment; expect a named failure**

Run: `cargo test --lib pv18_peer -- --ignored` (in `src-core`)
Expected: FAIL, panic text `set PV18_ROLE (serve|send), PV18_DIR and PV18_ADDR`.

- [ ] **Step 3: Two-process loopback run on Windows**

In two shells, same fresh `PV18_DIR`, `PV18_ADDR=127.0.0.1:47118`, roles
`serve` and `send`, each running `cargo test --lib pv18_peer -- --ignored --nocapture`.
Expected: both `test result: ok. 1 passed`, both print `pv18 … ok n=5`.

- [ ] **Step 4: Mutation control**

Temporarily make the send side send `text.replace("\r\n", "\n")`. Re-run
Step 3. Expected: serve side FAILS (CRLF sample never arrives). Revert;
`git diff src-core/src/sync.rs` shows only the new test.

- [ ] **Step 5: Add `--skip pv18_peer` to the `--ignored` steps**

`macos.yml`: `cargo test -- --ignored --test-threads=1 --skip pv18_peer`.
`linux.yml` x11 and sway: append `--skip pv18_peer` after the existing
`--skip start_says_not_supported`.

- [ ] **Step 6: Gates and close**

Run each as its own command, in `src-core`: `cargo fmt --check`,
`cargo clippy --all-targets -- -D warnings`, `cargo cov` (≥ 95 %; the
ignored test's lines are uncovered, record the new figure).
Close: `bash .claude/skills/dev/scripts/task-done-checked docs/superpowers/plans/2026-12-07-pv-18-desktop-interop.md 1 <BASE> -- cargo test --manifest-path src-core/Cargo.toml`.

### Task 2: Windows CI workflow

**Files:**

- Create: `.github/workflows/windows.yml`

**Interfaces:**

- Consumes: `--skip pv18_peer` from Task 1.
- Produces: workflow `windows`, artifact `pastevia-windows-nsis`.

- [ ] **Step 1: Write `windows.yml`**

Copy `macos.yml`, then: `name: windows`, path filter
`.github/workflows/windows.yml`, concurrency group `windows-${{ github.ref }}`,
`runs-on: windows-latest`, environment step
`systeminfo | findstr /B /C:"OS Name" /C:"OS Version"` then
`rustc --version` and `node --version` (`shell: pwsh` is the default),
ignored step `cargo test -- --ignored --test-threads=1 --skip pv18_peer`,
build step `pnpm tauri build --bundles nsis`, artifact
`pastevia-windows-nsis` from `src-core/target/release/bundle/nsis/*.exe`.

- [ ] **Step 2: Check the workflow against `macos.yml`**

Run: `diff .github/workflows/macos.yml .github/workflows/windows.yml`
Expected: only the lines named in Step 1 differ. The real check is the
first CI run after the push (Task 3 Step 4 records it). If a Windows
runner cannot use the clipboard in the `--ignored` step, record the
failure and ask the owner before dropping the step.

- [ ] **Step 3: Close**

`bash .claude/skills/dev/scripts/task-done-checked docs/superpowers/plans/2026-12-07-pv-18-desktop-interop.md 2 <BASE> -- cargo test --manifest-path src-core/Cargo.toml`.
The CI run itself needs a push, which waits for the owner's yes (phase 7).

### Task 3: Windows ↔ WSL runs and the report

**Files:**

- Create: `docs/verification/PV-18.md`

**Interfaces:**

- Consumes: `pv18_peer` (Task 1), `windows.yml` (Task 2).

- [ ] **Step 1: WSL serves, Windows sends**

Fresh directory `C:\Users\Weerapat\AppData\Local\Temp\pv18-<n>` (WSL:
`/mnt/c/Users/Weerapat/AppData/Local/Temp/pv18-<n>`). WSL: build in a
Linux target dir (`CARGO_TARGET_DIR=~/pv18-target`) so the Windows
`target/` is untouched; `PV18_ROLE=serve PV18_ADDR=0.0.0.0:47118`.
Windows: `PV18_ROLE=send PV18_ADDR=127.0.0.1:47118` (WSL NAT forwards
localhost). Record both outputs, `uname -a`, `lsb_release -ds`, Windows
build.

- [ ] **Step 2: Windows serves, WSL sends**

Windows: `PV18_ROLE=serve PV18_ADDR=0.0.0.0:47119`. WSL: `PV18_ROLE=send`,
`PV18_ADDR=<Windows host IP from ip route | awk '/default/ {print $3}'>:47119`.
If the Windows firewall blocks it, record the error, ask the owner for a
one-time Allow, re-run. Record outputs.

- [ ] **Step 3: Delete the shared directories**

Both `pv18-*` directories and `~/pv18-target` removed; record `ls` showing
them gone.

- [ ] **Step 4: Write `docs/verification/PV-18.md`**

Same shape as `PV-14.md`: what was built; a pair matrix
(Windows↔Windows two PCs, Windows↔Linux, Windows↔macOS, macOS↔Linux,
macOS↔macOS, Linux↔Linux) with result and evidence (commands, outputs, CI
run URLs from PV-16/PV-17 and, once pushed, `windows.yml`); checks that the
test can fail (Task 1 Steps 2 and 4); limits (WSL is not desktop Linux, no
pairing or mDNS across OSes, no Mac); manual steps for each not-verified
pair using `pv18_peer`. Then `pnpm exec biome format --write` on it, diff
(whitespace only), and `pnpm lint`.

- [ ] **Step 5: Close**

`bash .claude/skills/dev/scripts/task-done-checked docs/superpowers/plans/2026-12-07-pv-18-desktop-interop.md 3 <BASE> -- cargo test --manifest-path src-core/Cargo.toml`.
