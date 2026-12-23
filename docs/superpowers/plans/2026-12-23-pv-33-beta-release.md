# PV-33 Beta Release Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A pushed tag `v1.0.0-beta.1` produces a draft GitHub pre-release with a checkable Windows installer, and the repository has the documents a small group of testers needs.

**Architecture:** One new workflow with two jobs: `build` (read-only) and `publish` (write, runs no project code). Rust tests in `installer_tests` pin the version and the workflow's safety rules. The rest is documentation.

**Tech Stack:** GitHub Actions, Tauri v2 NSIS bundler, `gh`, Rust tests, Markdown.

**Spec:** `docs/superpowers/specs/2026-12-23-pv-33-beta-release-design.md`

## Global Constraints

- Version: `1.0.0-beta.1`. Tag: `v1.0.0-beta.1`. `src-core/gen/apple` keeps `0.1.0`.
- No comments in code or config files (AGENTS.md).
- Release tools: Rust `1.100.0`, Node `26.13.0`, pnpm from `packageManager` (`12.23.0`).
- Documents are Thai; the issue forms are Thai and English.
- Never write that two builds give the same bytes, or that a platform is ready without evidence in `docs/verification/PV-32.md`.
- No commit, push or tag without the owner's yes. Each task is recorded as `BASE..working-tree` with `BASE` = `25ebdd6`.

## Review Focus

- The tag does not match the version: the build stops before it compiles (Task 2, step 3).
- The release notes for the version are missing: the build stops before it compiles (Task 2, step 3).
- An action's tag is moved to other code: the workflow keeps using the pinned commit (Task 2, step 1).
- The release becomes public by itself: it is always a draft and a pre-release (Task 2, step 1).
- A tester has no GitHub login: the documents give the checksum as the second way and say what it does not prove (Task 3, step 1).

---

### Task 1: Version `1.0.0-beta.1`

**Files:**

- Modify: `package.json`, `src-core/tauri.conf.json`, `src-core/Cargo.toml`, `src-core/Cargo.lock`
- Test: `src-core/src/lib.rs`, module `installer_tests`

**Interfaces:**

- Produces: the version string `1.0.0-beta.1`, which Task 2 compares with the tag.

- [ ] **Step 1: Write the test `versions_agree`.** It parses `../../package.json` with `include_str!` and asserts that its `version` and `conf()["version"]` both equal `env!("CARGO_PKG_VERSION")`.
- [ ] **Step 2: Change only `src-core/Cargo.toml` to `1.0.0-beta.1`.** Run `cargo test --lib installer_tests::versions_agree`. Expected: FAIL, left `0.1.0`, right `1.0.0-beta.1`.
- [ ] **Step 3: Change `package.json` and `tauri.conf.json`.** The same command passes. `git diff src-core/Cargo.lock` shows only the `pastevia` version line.

### Task 2: Release workflow

**Files:**

- Create: `.github/workflows/release.yml`
- Test: `src-core/src/lib.rs`, module `installer_tests`

**Interfaces:**

- Consumes: the version from Task 1 and `docs/releases/<version>.md` from Task 3.
- Produces: release assets `Pastevia_1.0.0-beta.1_x64-setup.exe` and `SHA256SUMS.txt`.

- [ ] **Step 1: Write two tests that read the workflow with `include_str!`.** Run them. Expected: compile error, the file does not exist.
  - `release_actions_are_pinned_by_commit`: there is at least one `uses:` line, and in each one the part after `@` is 40 hexadecimal characters.
  - `release_stays_a_draft`: the text contains exactly one `gh release create`, and that command has `--draft`, `--prerelease` and `--verify-tag`.
- [ ] **Step 2: Create the workflow.** `on.push.tags: ["v*"]`, top-level `permissions: contents: read`.
- [ ] **Step 3: Job `build` on `windows-latest`, `timeout-minutes: 60`, `defaults.run.shell: bash`.** Steps in this order:
  1. checkout with `persist-credentials: false`
  2. `test "$GITHUB_REF_NAME" = "v$(node -p "require('./package.json').version")"`
  3. `test -s "docs/releases/${GITHUB_REF_NAME#v}.md"`
  4. pnpm, Node `26.13.0`, Rust `1.100.0`, with no build cache
  5. `pnpm install --frozen-lockfile`
  6. `pnpm test`
  7. `cargo test --locked` in `src-core`
  8. `pnpm tauri build --bundles nsis -- --locked`
  9. copy the one `.exe` to `release/`, write `release/SHA256SUMS.txt` with `sha256sum`, copy the notes to `release/notes.md`
  10. upload `release/` as the artifact `release`, `if-no-files-found: error`
- [ ] **Step 4: Job `publish` on `ubuntu-24.04`, `needs: build`, no checkout.** Permissions: `contents: write`, `id-token: write`, `attestations: write`. Steps: download the artifact; `actions/attest` with `subject-path: release/*.exe`; `gh release create "$GITHUB_REF_NAME" release/*.exe release/SHA256SUMS.txt --repo "$GITHUB_REPOSITORY" --draft --prerelease --verify-tag --title "Pastevia ${GITHUB_REF_NAME#v}" --notes-file release/notes.md`, with `GH_TOKEN` set to `github.token`.
- [ ] **Step 5: Use these commits.**

  | Action                            | Commit                                     |
  | --------------------------------- | ------------------------------------------ |
  | `actions/checkout` v5             | `fbc6f3992d24b796d5a048ff273f7fcc4a7b6c09` |
  | `actions/setup-node` v5           | `a0853c24544627f65ddf259abe73b1d18a591444` |
  | `pnpm/action-setup` v4            | `b906affcce14559ad1aafd4ab0e942779e9f58b1` |
  | `actions/upload-artifact` v4      | `ea165f8d65b6e75b540449e92b4886f43607fa02` |
  | `actions/download-artifact` v5    | `634f93cb2916e3fdff6788551b99b062d0335ce0` |
  | `actions/attest` v4.2.2           | `1e69f48acb82d1966a394da916b4c1698aa569d6` |
  | `dtolnay/rust-toolchain` (master) | `d915a31d3cb64096b97269d1c7dd6373c82e7d31` |

- [ ] **Step 6: Run `cargo test --lib installer_tests`.** Expected: all pass. Then remove `--draft` and shorten one commit in turn, read each changed line, and see the matching test fail. Restore both.
- [ ] **Step 7: Run `go run github.com/rhysd/actionlint/cmd/actionlint@latest .github/workflows/release.yml`.** Expected: no output. This downloads actionlint into the Go cache and adds nothing to the repository.

### Task 3: Documents

**Files:**

- Create: `docs/releases/1.0.0-beta.1.md`, `CONTRIBUTING.md`
- Modify: `README.md`, `SECURITY.md`

- [ ] **Step 1: Write the release notes.** Sections: what it does; platform status (the spec's table); download check; install and uninstall; known limits; report a problem.
  - Check: `gh attestation verify .\Pastevia_1.0.0-beta.1_x64-setup.exe --repo patkam/pastevia --signer-workflow patkam/pastevia/.github/workflows/release.yml --source-ref refs/tags/v1.0.0-beta.1`, which needs a GitHub login. Without one: `Get-FileHash` against `SHA256SUMS.txt`, which finds a damaged download but not a swapped file.
  - Limits: not signed, so SmartScreen warns; sync between two physical PCs not verified; no background sync on phones; an attestation does not prove that the code is safe; every other limit is taken from PV-32 and named with its source.
- [ ] **Step 2: Write `CONTRIBUTING.md`.** Setup (link to README), project rules (AGENTS.md in short), gates, building a release version with Rust `1.100.0`, Node `26.13.0` and `--locked`, what that does and does not promise, how to make a release (version, notes, all workflows green, tag, install the draft, publish).
- [ ] **Step 3: Update `README.md`.** Status line, features now present, platform table, download and check section in place of the build-it-yourself install steps, links to CONTRIBUTING and the release notes. Every feature named must exist in the code or in a `docs/verification` file.
- [ ] **Step 4: Update `SECURITY.md`.** Supported: `1.0.0-beta.1` on Windows 11 and `main`. The reporting link stays; it works since private reporting was turned on.
- [ ] **Step 5: Check.** `pnpm lint` passes, every relative link in the four files points to a file that exists, and every command in them was run or is marked as not run in Task 5.

### Task 4: Issue forms

**Files:**

- Create: `.github/ISSUE_TEMPLATE/bug_report.yml`, `feature_request.yml`, `config.yml`

- [ ] **Step 1: Bug form, label `bug`.** Required: what happened, steps, version, platform (dropdown: Windows, web client, Linux, macOS, Android, iOS), connection (LAN, relay, not sure). Optional: second device, screenshots. A required checkbox confirms that no clipboard content, pairing code, key or relay address is included.
- [ ] **Step 2: Feature form, label `enhancement`.** Required: the problem. Optional: the idea.
- [ ] **Step 3: `config.yml`.** `blank_issues_enabled: false`, one contact link to `https://github.com/patkam/pastevia/security/advisories/new`.
- [ ] **Step 4: Check.** All three files parse as YAML, and each form has `name`, `description` and a `body` whose `id` values are unique. GitHub's own check happens after the push.

### Task 5: Evidence

**Files:**

- Create: `docs/verification/PV-33.md`

- [ ] **Step 1: Build the installer with the new version.** `pnpm tauri build --bundles nsis -- --locked`. Expected: `Pastevia_1.0.0-beta.1_x64-setup.exe`. Use a separate `CARGO_TARGET_DIR` so that a running app or another session is not disturbed.
- [ ] **Step 2: Run every gate in AGENTS.md** and read each result. Independent gates may run side by side; `cargo cov` runs without another Rust build next to it, because timing tests failed that way before.
- [ ] **Step 3: Write the evidence file.** Acceptance criteria, gates, what was checked, and what is not verified: the workflow until a tag is pushed, the attestation, the installer run, the issue forms on GitHub.

## After the tasks

1. Review (`superpowers:requesting-code-review`, then `ponytail:ponytail-review`).
2. With the owner's yes: commit on `pv-33-beta-release` and push, then read all workflows, iOS and Android included.
3. With the owner's yes: merge to `main`, push the tag, read the `release` workflow, and run the attestation check on the downloaded file.
4. The owner installs the draft's file and presses Publish. Then `docs/verification/PV-33.md` and Notion get the results.
