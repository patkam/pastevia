# Windows MVP Hardening Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One running copy of Pastevia, a visible warning when the installer
cannot add a firewall rule, and a README note on what the checksum protects.

**Architecture:** `tauri-plugin-single-instance` is the first plugin on the
builder in `run()` and calls the existing `show_main`. The NSIS post-install
hook pops each `netsh add rule` exit code and warns on failure. Rust tests in
`src-core/src/lib.rs` pin both by reading source text, as `installer_tests`
and `no_print_tests` already do.

**Tech Stack:** Tauri 2, `tauri-plugin-single-instance` 2, NSIS, Rust tests.

**Spec:** `docs/superpowers/specs/2026-12-03-windows-mvp-hardening-design.md`

## Global Constraints

- Warn and continue on a failed add rule; silent install skips the dialog
  (`/SD IDOK`).
- A second launch exits; the first copy shows its main window.
- No commits before phase 7; all AGENTS.md gates must pass, coverage ≥ 95%.

## Review Focus

- The window is hidden in the tray when the second launch happens: Task 1
  real check hides the window first, then launches again.
- The plugin registered after `setup` or another plugin (the plugin docs
  require it first): Task 1 test pins the order.
- A new add rule added later without a check: Task 2 test covers every add
  line, not a fixed count.
- `Pop` misplaced so it pops another command's value: Task 2 test requires
  `Pop $0` on the line right after each add line.

---

### Task 1: Single instance

**Files:**

- Modify: `src-core/Cargo.toml` (`tauri-plugin-single-instance = "2"`),
  `src-core/src/lib.rs` (`run()`, `installer_tests` or a new
  `single_instance_tests` module)

- [ ] **Step 1: Failing test** `single_instance_is_the_first_plugin`: in
      `include_str!("lib.rs")`, the text after `tauri::Builder::default()` (the
      first occurrence after `pub fn run()`) starts, after whitespace, with
      `.plugin(tauri_plugin_single_instance::init(`.
- [ ] **Step 2: Run** `cargo test --lib single_instance_is_the_first_plugin`.
      Expected: FAIL.
- [ ] **Step 3:** Add the dependency and
      `.plugin(tauri_plugin_single_instance::init(|app, _, _| show_main(app)))`
      as the first call on the builder.
- [ ] **Step 4: Run** the test. Expected: PASS.
- [ ] **Step 5: Real check:** `pnpm tauri build --debug --no-bundle`; start
      `target\debug\pastevia.exe`, close its window (it hides to the tray),
      start it again. Expected: the second process exits within 5 s, one
      `pastevia` process remains, its window is visible again
      (`IsWindowVisible` via PowerShell or a screenshot).

### Task 2: Installer warns when a firewall rule fails

**Files:**

- Modify: `src-core/windows/hooks.nsh`, `src-core/src/lib.rs`
  (`installer_tests`)

- [ ] **Step 1: Failing test** `every_add_rule_checks_its_exit_code`: for
      every line in `NSIS_HOOK_POSTINSTALL` containing `add rule`, the next
      non-blank line is `Pop $0` and the line after it contains `${If} $0 != 0`;
      the block before the next `${EndIf}` contains `MessageBox` and `/SD IDOK`.
- [ ] **Step 2: Run** `cargo test --lib every_add_rule_checks_its_exit_code`.
      Expected: FAIL.
- [ ] **Step 3:** After each add line in `hooks.nsh`: `Pop $0`, then
      `${If} $0 != 0` / `MessageBox MB_ICONEXCLAMATION|MB_OK "<Thai text naming
  the port>" /SD IDOK` / `${EndIf}`. Include `LogicLib.nsh` only if the Tauri
      template does not already.
- [ ] **Step 4: Run** `cargo test --lib installer_tests`. Expected: all pass.
- [ ] **Step 5:** `pnpm tauri build` succeeds (NSIS compiles the hook).

### Task 3: README checksum note

- [ ] **Step 1:** In README's install section, after the checksum step, add
      that a checksum beside the installer detects a damaged download, not a
      replaced one, because both can be swapped together.
- [ ] **Step 2:** `pnpm exec biome format --write README.md`, diff
      (whitespace only), `pnpm lint`.
