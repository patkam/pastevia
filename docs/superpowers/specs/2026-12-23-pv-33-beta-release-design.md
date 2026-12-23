# PV-33 — Beta release and community files (design)

Date: 2026-12-23. Size: small change (short design).

## Intent

Notion PV-33 (P1, NFR-04/05): release notes, contributor guide, issue
templates, reproducible build guidance. Acceptance: documents and artifacts can
be checked, unfinished features are named clearly, real test results and limits
are recorded.

The why: a small group of testers tries Pastevia first (user, 2026-12-23). They
must be able to install it, check where the file came from, know what is not
ready, and report problems.

## Decided with the user

- The audience is a small group of testers, not the public at large.
- Approach A: GitHub Actions builds the release.

## Goals

- **Version `1.0.0-beta.1`** in `package.json`, `src-core/tauri.conf.json`,
  `src-core/Cargo.toml` and `src-core/Cargo.lock`. A Rust test fails when the
  three files disagree. `1.0.0` stays free until PV-32 is Done.
- **`.github/workflows/release.yml`**, started by a pushed tag `v*`:
  - A build job with read-only permissions stops if the tag is not `v` plus the
    version, runs `pnpm test` and `cargo test`, builds the NSIS installer from
    the lock files, and writes `SHA256SUMS.txt`.
  - A second job, the only one with write permissions, runs no project code. It
    attests the installer and creates a **draft** pre-release with the
    installer, the checksum file and the release notes.
  - Rust, Node and every action are pinned to exact versions, the actions by
    commit SHA.
- **`docs/releases/1.0.0-beta.1.md`** (Thai), used as the text of the release:
  what works, status per platform, known limits, how to check the file, how to
  install, how to report a problem.
- **`CONTRIBUTING.md`** (Thai): setup, project rules, gates, the build steps
  with exact tool versions, and how to make a release. It links to README and
  does not repeat it.
- **`.github/ISSUE_TEMPLATE/`** (Thai and English): a bug form, a feature form,
  and a `config.yml` that sends security reports to private reporting. The bug
  form tells people not to paste clipboard content, pairing codes or keys.
- **`README.md` and `SECURITY.md`**: current features, platform status, the
  download and check steps, the supported version.
- **`docs/verification/PV-33.md`**: evidence, results and limits.

## Platform status in the release notes

The status comes from `docs/verification/PV-32.md` and is not raised here.

| Platform                   | Status in the beta                                       |
| -------------------------- | -------------------------------------------------------- |
| Windows 11                 | Supported, installer provided                            |
| Web client (Chrome)        | Supported, but the tester must host a relay              |
| Linux, macOS, Android, iOS | Experimental, build from source, no file in this release |

## Steps that need the owner

- Turn on private vulnerability reporting on GitHub. It is off, so the link in
  `SECURITY.md` does not work. Approval of this design covers turning it on.
- Say yes to the commit, the push and the tag. Each is asked for separately.
- Install the file from the draft release on a real PC, then publish the draft.
  The current installer has not been run since PV-15.

## Non-goals

- Code signing, auto-update, winget, app stores.
- Packages for other platforms, a hosted relay.
- A code of conduct, a pull request template, a changelog tool.
- Closing PV-32. It stays open and the release notes say so.

## Anti-goals

- A release that reaches testers without the owner pressing Publish.
- Saying that two builds give the same bytes. The guidance promises the same
  source, lock files and tool versions only.
- Calling a platform ready without evidence.

## Approaches

- **A — CI builds a draft release (picked).** The attestation ties the file to
  this repository, workflow and commit. Costs one workflow, and only a real tag
  tests it from end to end.
- B — Build on the owner's PC and upload. No workflow, but only a checksum,
  which someone who swaps the file can swap too.
- C — Share the artifact of the `windows` workflow. No new code, but it needs a
  GitHub login, expires, and has no release page.

An attestation shows where a file was built. It does not show that the code is
safe, and it does not stop the SmartScreen warning.

## Risks to check while building

- The NSIS bundler must accept a version with `-beta.1`. Checked by a local
  build before the tag is pushed.
- The iOS files in `src-core/gen/apple` keep `0.1.0`, because Apple version
  numbers must be numeric. The iOS and Android workflows must still pass with
  the new version.
- The `linux` workflow failed on `25ebdd6` with `http status: 504` while
  downloading AppRun. Run it again before the tag.

## Left to the builder

- The exact fields in the issue forms and the wording of the documents.
