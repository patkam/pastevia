# PV-32 Regression and Security Review Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A pass/fail report per platform for the current code, with every blocker fixed or named.

**Architecture:** Each task runs one area and writes its rows into `docs/verification/PV-32.md` at once. Findings go into one list in that file. Task 11 fixes the blockers, test first; Task 12 re-runs the gates and writes the verdict.

**Tech Stack:** Rust, Tauri 2, React, Go, WASM, WSL2 Ubuntu 24.04, Android emulator.

**Spec:** `docs/superpowers/specs/2026-12-22-pv-32-regression-security-review-design.md`

## Global Constraints

- Base is `9082e27`. No commit or push without the owner's yes.
- Results are **Pass**, **Fail** or **Not verified**, each with the command and the line read. A result from one platform never fills another platform's row.
- No comments in code or configuration files (`AGENTS.md`).
- No new dependency in the repository. `axe-core`, `cargo-llvm-cov` and `govulncheck` are tools, installed outside it.
- Coverage stays at 95 % or more in `src-app`, `src-core` and `relay`.
- The PC has 16 GB of memory: one Rust build at a time across Windows, WSL2 and Android. Light checks may run beside it.
- The owner's app data is `%APPDATA%\com.pastevia.app`. No task opens the real app before Task 10 step 1 has copied that folder.
- A finding is a **blocker** only by section 6 of the spec.

## Review Focus

1. Two devices on different versions: text must still sync, and a new content type must be refused without ending text sync. Task 4.
2. Data from an older version (`settings.json`, `peers.json`, `history.db`): the app must start and keep pairings. Task 10.
3. Text at exactly 65,536 bytes and one byte over, in Thai: the first arrives whole, the second is refused with a message. Task 4.
4. Link lost in the middle of a file: the receiver keeps nothing partial and the sender sees an error. Task 4.
5. A long Thai label, 200 % zoom or a narrow window: no control may be cut off. Task 9.

---

### Task 1: Windows gates and report skeleton

**Files:**

- Create: `docs/verification/PV-32.md`

**Interfaces:**

- Produces: the report sections `Results` (platform by area), `Findings` (`F1`, `F2`, … with severity, evidence, status), `Threats`, `Not verified`, `Gates`. Later tasks add rows only.

- [ ] **Step 1:** Create the report with those sections and a header naming the date, the base and the hardware.
- [ ] **Step 2:** Run each command in `AGENTS.md` on its own, with `CHROMEDRIVER=C:/chromedriver-win64/chromedriver.exe` for the browser test. Record test counts and coverage. Expected: every command succeeds.
- [ ] **Step 3:** Run `pnpm build:web`, then `pnpm tauri build --bundles nsis`. Record the installer's size.
- [ ] **Step 4:** Record as a finding: since PV-31a and PV-31b, the `windows.yml` step `cargo test -- --ignored` also runs `clipboard_round_trip` and `copied_file_is_saved_with_the_dialog`, which need a person. Confirm by reading both tests and the workflow.

### Task 2: Linux on WSL2

- [ ] **Step 1:** Clone the repository to `~/pv32` in WSL from `/mnt/c/Users/Weerapat/Projects/MYAPP/pastevia` and check out `9082e27`. Use `CARGO_TARGET_DIR=$HOME/pv32-target`. Do not touch the older `~/pv17-*` and `~/pv29` folders.
- [ ] **Step 2:** Run `pnpm install --frozen-lockfile`, `pnpm lint`, `pnpm test`, `pnpm build`.
- [ ] **Step 3:** In `src-core`, run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.
- [ ] **Step 4:** Run the ignored tests with the exact `sway` and `weston` commands from `linux.yml`, with `~/go-sdk/bin` on `PATH`. For x11 use Xvfb over TCP as in `PV-17.md`, because WSL mounts `/tmp/.X11-unix` read-only.
- [ ] **Step 5:** `cargo install cargo-llvm-cov --locked`, then `cargo cov`. Expected: 95 % or more.
- [ ] **Step 6:** `pnpm tauri build --bundles deb`. Record the size. Start the built app under WSLg with `WEBKIT_DISABLE_DMABUF_RENDERER=1` and a separate `XDG_DATA_HOME`; the window opens.

### Task 3: Relay and web client tests

- [ ] **Step 1:** In `relay`, run `go test -race -count=1 ./...`. Expected: `ok`, no `DATA RACE`.
- [ ] **Step 2:** Start the release relay with `-web`. Read the response headers of `/` and `/v1/ws` and compare them with `relay/README.md` and ADR 0001: Content Security Policy present, a wrong `Origin` refused.
- [ ] **Step 3:** Record which browsers' rows come from the current code and which stay Not verified (Firefox, Safari, mobile browsers).

### Task 4: Network and performance

**Files:**

- Test: `src-core/src/sync.rs` (`net_tests`), only where step 5 finds no existing test

- [ ] **Step 1:** Run `pv18_peer` as in `PV-18.md`, current code on both sides: Windows to WSL2 and WSL2 to Windows. Expected: `ok n=5` on both sides, twice.
- [ ] **Step 2:** Version skew. Build `1ab695e` in a second WSL clone, `~/pv32-old`, and run `pv18_peer` with old and new in both directions. Expected: `ok n=5`.
- [ ] **Step 3:** From the code, find what an old receiver answers to an image, rich text and a file, and what the current sender then shows. Text sent afterwards must still arrive. Name the test that proves it.
- [ ] **Step 4:** On Windows in release, run on their own: `loopback_latency_p95_under_500ms` (three times, `--nocapture`), `largest_file_over_loopback`, `largest_file_through_go_relay`, `worst_case_is_fast`. Then `through_go_relay`. Compare the file times with `PV-31c.md`.
- [ ] **Step 5:** Find the existing tests for Review Focus 3 and 4. For each one that is missing, write it, with a control that removes the protection and fails:

```text
thai_text_at_the_limit_arrives_whole        65,536 bytes -> Ok, inbox text equal
thai_text_over_the_limit_is_refused         65,537 bytes -> Err, inbox empty
file_cut_off_midway_leaves_nothing          sender Err, receiver files() empty, budget returned
```

- [ ] **Step 6:** Write the owner's checklist for two real PCs and a real phone into the report: pair, send text both ways, auto sync, revoke, Wi-Fi off and on, packet capture. Each has its expected result. All rows stay Not verified.

### Task 5: Android emulator

- [ ] **Step 1:** Start AVD `Galaxy_Tab_A11`. Build with `pnpm tauri android build --debug --target x86_64 --apk`.
- [ ] **Step 2:** `gradlew connectedX86_64DebugAndroidTest -x rustBuildX86_64Debug` in `src-core/gen/android`. Expected: `failures="0"` in the JUnit XML.
- [ ] **Step 3:** Install the APK and start it. Expected: no `FATAL EXCEPTION` in `adb logcat`, and no clipboard text in the log after a paste of a marker string.

### Task 6: Windows system tests

These overwrite the clipboard. The owner approved this with the design.

- [ ] **Step 1:** Tell the owner in one line, then run:

```text
cargo test -- --ignored --test-threads=1 --skip pv18_peer --skip tests::clipboard_round_trip --skip copied_file_is_saved_with_the_dialog --skip largest_file --skip worst_case_is_fast --skip through_go_relay
```

`tests::` matters: a bare `clipboard_round_trip` also skips `system_clipboard_round_trips_unicode_and_multiline`. Expected: 0 failed, `idle_uses_no_cpu` in the list.

- [ ] **Step 2:** Leave `clipboard_round_trip` and `copied_file_is_saved_with_the_dialog` for the owner's session in Task 10.

### Task 7: Dependencies and configuration

- [ ] **Step 1:** For each `cargo audit` and `pnpm audit` finding, run `cargo tree -i <crate> --target <triple>` or `pnpm why`. Record the platform it ships on, whether our code reaches it, and the action. Check whether `shadcn` is needed at run time or only for its CSS file.
- [ ] **Step 2:** `go install golang.org/x/vuln/cmd/govulncheck@latest`, then `govulncheck ./...` in `relay`.
- [ ] **Step 3:** Compare the permissions in `capabilities/default.json` with the commands registered in `lib.rs` and the calls in `src-app`. A command nobody calls is a finding. Check the CSP, the Android manifest and the release `usesCleartextTraffic` value.
- [ ] **Step 4:** Search the working tree and `git log -p` for private keys, tokens and `.env` files. Report locations only, never values.

### Task 8: Security review

- [ ] **Step 1:** Fill the `Threats` table: every threat in ADR 0001, 0002 and 0003 and every criterion on the Notion page "04 — Security & Privacy", with its control and the test that proves it. Run those tests by name. A threat without a test is a finding.
- [ ] **Step 2:** Dispatch three fresh reviewers, read-only, over `git diff 1ab695e..9082e27`. Each gets the threat model and its files, and must return an attack with input and result, not style notes:
  - pairing and transport: `pairing_session.rs`, `pair_link.rs`, `transport/`, `proto/`
  - received data: `sync.rs`, `html.rs`, `rich/`, `files.rs`, `picture.rs`, `history.rs`, `budget.rs`, `commands.rs`
  - relay and browser: `relay/`, `wasm/`, `src-web-client/`
- [ ] **Step 3:** Reproduce each finding with a failing test or a run. Mark it confirmed or refuted, with the evidence.

### Task 9: Accessibility

- [ ] **Step 1:** In the scratchpad, make a Vite config that serves `src-app` with a fake Tauri IPC filled with two paired devices, received text, an image and a file. Load `axe-core` from the scratchpad. Nothing goes into the repository.
- [ ] **Step 2:** Scan every view in light and dark, Thai and English. Repeat for the web client. Record rule, element and impact.
- [ ] **Step 3:** With Tab, Shift+Tab, Enter and Space only: pair, send, copy, pause, revoke, change settings. Focus is visible at each stop and is not lost after an item is deleted.
- [ ] **Step 4:** Check 200 % zoom and a 400 px wide window in Thai: no control is cut off or unreachable.

### Task 10: Real app runs

The owner is needed for this task.

- [ ] **Step 1:** Ask the owner to close Pastevia. Copy `%APPDATA%\com.pastevia.app` to the scratchpad and compare the copy with the source.
- [ ] **Step 2:** Open the release build on that existing data. Expected: it starts, and the paired devices and settings are still there. Record start time and memory.
- [ ] **Step 3:** Pair with the emulator (`10.0.2.2`, as in `PV-19.md`) and send one text each way. Pair with Chrome through a local relay as in `PV-30.md` and send one text each way. Revoke both; a send after that is refused.
- [ ] **Step 4:** The owner copies formatted text, then runs `clipboard_round_trip`; copies a file, then runs `copied_file_is_saved_with_the_dialog`.
- [ ] **Step 5:** Close the app, restore the copied folder and compare it again. Stop the relay and the emulator.

### Task 11: Fix blockers

Runs once per confirmed blocker. With none, record "no blocker found" and go on.

- [ ] **Step 1:** Use superpowers:systematic-debugging to find the cause. If the fix needs a protocol change or a new design, stop and ask the owner.
- [ ] **Step 2:** Write the regression test in the module that owns the code. Run it and read the failure.
- [ ] **Step 3:** Make the smallest fix. Run the test, then that module's tests. Remove the fix once to see the test fail again.
- [ ] **Step 4:** A changed security rule goes to a fresh reviewer before it counts as fixed.
- [ ] **Step 5:** Set the finding's status in the report and list other findings as proposed tickets.

### Task 12: Final gates and verdict

- [ ] **Step 1:** If Task 4 or 11 changed code, run all of Task 1 step 2 again, and Task 2 step 3 and Task 5 step 2 on the changed code. Runs made before the change are marked as such.
- [ ] **Step 2:** Give each platform **Ready**, **Blocked** or **Not verified** by section 7 of the spec. State whether each PV-32 acceptance criterion is met.
- [ ] **Step 3:** Update `SECURITY.md` or `README.md` only where a result contradicts them.
- [ ] **Step 4:** Run `pnpm exec biome format --write docs/verification/PV-32.md`, then `pnpm lint`.
- [ ] **Step 5:** Remove `~/pv32`, `~/pv32-old` and `~/pv32-target`, which this plan created.
