# PV-31 Rich Text and File Sharing Spike Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Measure rich text and file handling on the owner's Windows PC with a
throwaway prototype, then write ADR 0003 and `docs/verification/PV-31.md`
from the measured numbers.

**Architecture:** One temporary test module, `src-core/src/spike_pv31.rs`,
declared `#[cfg(test)]` in `lib.rs`. Every test in it is `#[ignore]` and
prints its numbers with `println!`, run with `-- --ignored --nocapture`.
`ammonia` is added as a temporary dev-dependency. Task 5 deletes the module,
the `mod` line and the dev-dependency, so `main` gains only the two docs.

**Tech Stack:** Rust 2024, tokio, `arboard` 3.7, `ammonia` (temporary),
existing `sync::send_image_to` / `send_image_relay`, Go relay from `relay/`,
PowerShell for the NTFS stream check.

**Spec:** `docs/superpowers/specs/2026-12-16-pv-31-rich-text-files-spike-design.md`

## Global Constraints

- BASE for this plan: `cf555d1`. No commit before phase 7.
- No comments in code (AGENTS.md). Test names carry the intent.
- Nothing from the prototype stays: after Task 5, `git status` shows only
  the ADR, the verification doc, the spec and this plan.
- Platform: Windows 11 only. Every other platform is written as
  **not measured**.
- Wire format unchanged: `clipboard.chunk`, `CHUNK_BYTES = 48 * 1024`,
  `MAX_IMAGE_BYTES = 10 * 1024 * 1024`, LAN `MAX_FRAME` = 397,312 bytes,
  relay frame 512 KiB.
- Proposed limits to confirm or replace: 1 MiB of HTML, 100 MiB per file.
- Clipboard reads need the owner to copy the sample first; the agent asks,
  then runs the test. A source app that is not installed is recorded as
  "not available", never guessed.

## Review Focus

- HTML that `arboard` returns with the `CF_HTML` header still attached:
  the size table must say which form was measured (Task 1 prints the first
  bytes).
- A clipboard with text but no HTML (Notepad copy): `html()` must be
  recorded as an error, not a zero size (Task 1, `notepad` sample).
- Sanitizer output that is larger than its input, or empty for a non-empty
  input: Task 2 prints both sizes and asserts the output keeps the visible
  text.
- A file list holding a folder or several files: Task 3 records what
  `file_list()` returns for each.
- A filename that sanitizes to empty or to a reserved name: Task 4's table
  asserts every output is non-empty and not reserved.

---

### Task 1: HTML on the Windows clipboard

**Files:**

- Create: `src-core/src/spike_pv31.rs`
- Modify: `src-core/src/lib.rs` (add `#[cfg(test)] mod spike_pv31;`)

**Interfaces:**

- Produces: `fn read_html_sample() -> (Option<String>, Option<String>)`
  returning `(html, text)` from `arboard::Clipboard::new()?.get()`.

- [ ] **Step 1: Write `clipboard_html_sample`** (`#[ignore]`): calls
      `read_html_sample`, prints `html bytes`, `text bytes`, the first 120 bytes
      of the HTML, whether it contains `StartFragment:`, and the `html()` error
      when there is none.
- [ ] **Step 2: For each source, ask the owner to copy a sample, then run**
      `cargo test --lib spike_pv31::clipboard_html_sample -- --ignored --nocapture`
      Sources: Chrome (a formatted web paragraph with a link and an image),
      Edge (same page), Word (a paragraph with bold and a table), Excel
      (a 10 × 10 range), Notepad (plain text).
      Expected: `1 passed`, plus one printed row per source.
- [ ] **Step 3: Copy the printed rows into a scratch results file**
      `<scratchpad>/pv31-results.md`, one table row per source.

### Task 2: Sanitizing the samples

**Files:**

- Modify: `src-core/Cargo.toml` (`[dev-dependencies] ammonia = "4"`)
- Modify: `src-core/src/spike_pv31.rs`

**Interfaces:**

- Consumes: `read_html_sample` from Task 1.
- Produces: `fn sanitize(html: &str) -> String` using `ammonia::Builder`
  with: tags limited to `p br b strong i em u s span div a ul ol li table
  thead tbody tr td th h1 h2 h3 h4 h5 h6 blockquote pre code`;
  `url_schemes` = `["https"]`; `link_rel(Some("noopener noreferrer"))`;
  no `img`, no `style` attribute.

- [ ] **Step 1: Write `sanitizer_strips_active_content`** (not ignored):
      input `<p onclick="x()">hi<script>alert(1)</script><img src="https://t/x.png"><a href="javascript:y()">l</a><a href="https://e.com">ok</a></p>`;
      assert the output contains `hi`, `ok` and `https://e.com`, and contains
      none of `script`, `onclick`, `img`, `javascript:`.
- [ ] **Step 2: Run** `cargo test --lib spike_pv31::sanitizer_strips_active_content`
      Expected: FAIL to compile (`sanitize` not defined).
- [ ] **Step 3: Implement `sanitize`.**
- [ ] **Step 4: Run the same command.** Expected: `1 passed`.
- [ ] **Step 5: Write `clipboard_html_sanitized`** (`#[ignore]`): reads the
      sample, sanitizes it, times it with `Instant`, prints input bytes, output
      bytes and microseconds, asserts the output is non-empty when the input
      text is, then writes the result back with
      `set().html(&clean, Some(&text))`.
- [ ] **Step 6: For each source from Task 1, owner copies, agent runs**
      `cargo test --lib spike_pv31::clipboard_html_sanitized -- --ignored --nocapture`;
      owner pastes into Word and into a browser rich-text field and says what
      was lost. Record each row in the scratch results file.

### Task 3: Files on the clipboard

**Files:**

- Modify: `src-core/src/spike_pv31.rs`

- [ ] **Step 1: Write `clipboard_file_list_sample`** (`#[ignore]`): prints
      each path from `get().file_list()`, whether it is a directory, and its
      length; prints the error when there is none.
- [ ] **Step 2: Owner copies, agent runs**
      `cargo test --lib spike_pv31::clipboard_file_list_sample -- --ignored --nocapture`
      for: one file, three files, one folder, nothing (after copying text).
      Record each row.

### Task 4: Filename rules and Mark of the Web

**Files:**

- Modify: `src-core/src/spike_pv31.rs`

**Interfaces:**

- Produces: `fn safe_name(name: &str) -> String`: keep the last path
  component after `/` and `\`; drop control characters and the bidi
  controls U+202A–U+202E and U+2066–U+2069; replace `<>:"|?*` with `_`;
  trim trailing dots and spaces; prefix `_` when the stem (before the first
  `.`) is a reserved device name (`CON PRN AUX NUL COM1–COM9 LPT1–LPT9`,
  any case); cut to 200 bytes on a char boundary keeping the extension;
  return `file` when the result is empty.

- [ ] **Step 1: Write `safe_name_table`** (not ignored) with these exact
      pairs:

```text
"..\\a.txt"            -> "a.txt"
"../../etc/passwd"     -> "passwd"
"CON.txt"              -> "_CON.txt"
"con"                  -> "_con"
"a:b.txt"              -> "a_b.txt"
"report.pdf."          -> "report.pdf"
"x\u{202E}fdp.exe"     -> "xfdp.exe"
""                     -> "file"
"..."                  -> "file"
"a".repeat(300)+".txt" -> 200 bytes, ends with ".txt"
```

- [ ] **Step 2: Run** `cargo test --lib spike_pv31::safe_name_table`.
      Expected: FAIL to compile.
- [ ] **Step 3: Implement `safe_name`.**
- [ ] **Step 4: Run the same command.** Expected: `1 passed`.
- [ ] **Step 5: Write `writes_zone_identifier`** (`#[ignore]`): writes
      `pv31-motw.txt` into `std::env::temp_dir()`, then writes
      `[ZoneTransfer]\r\nZoneId=3\r\n` to `<path>:Zone.Identifier`, reads the
      stream back and asserts it starts with `[ZoneTransfer]`; prints the path.
- [ ] **Step 6: Run**
      `cargo test --lib spike_pv31::writes_zone_identifier -- --ignored --nocapture`,
      then `Get-Item <path> -Stream *` in PowerShell. Expected: a
      `Zone.Identifier` stream listed. Owner opens the file from Explorer's
      Properties and confirms the "came from another computer" notice. Record.

### Task 5: Chunked transfer cost, then remove the prototype

**Files:**

- Modify: `src-core/src/spike_pv31.rs`
- Delete at the end: `src-core/src/spike_pv31.rs`, the `mod` line in
  `lib.rs`, the `ammonia` dev-dependency (and its `Cargo.lock` entries).

**Interfaces:**

- Consumes: `sync::send_image_to`, `sync::send_image_relay`,
  `Picture::from_rgba`, and the receiver setup used by
  `sync::image_tests::image_receiver` and `sync::tests::through_go_relay`
  (copied into the spike module, not made public).

- [ ] **Step 1: Write `loopback_chunk_throughput`** (`#[ignore]`): builds
      one incompressible PNG from 1600 × 1600 random RGBA (asserting its size is
      between 9.5 MiB and 10 MiB), sends it over loopback TLS 1, 5 and 10 times
      in a row (10, 50, 100 MiB of payload), prints total ms and MiB/s per run,
      and prints the frame bytes per chunk (base64 + envelope) for one chunk.
- [ ] **Step 2: Run**
      `cargo test --release --lib spike_pv31::loopback_chunk_throughput -- --ignored --nocapture`.
      Expected: `1 passed` and three timing rows. Record.
- [ ] **Step 3: Write `relay_chunk_throughput`** (`#[ignore]`): same PNG,
      sent 1 and 5 times through the local Go relay. Run
      `cargo test --release --lib spike_pv31::relay_chunk_throughput -- --ignored --nocapture`.
      Expected: `1 passed` and two rows. Record.
- [ ] **Step 4: Record the computed receiver memory**: a single-file
      transfer holds `size` bytes plus one chunk; at 100 MiB that is
      104,857,600 + 49,152 bytes. Mark it computed, not measured.
- [ ] **Step 5: Delete the prototype** (files listed above), then run
      `git status --short`. Expected: only the spec, this plan and the two docs
      of Task 6 (once written) are new; `src-core/` shows no change.
- [ ] **Step 6: Run `cargo test`.** Expected: the same pass count as at
      BASE (record both numbers).

### Task 6: ADR 0003 and the verification doc

**Files:**

- Create: `docs/adr/0003-rich-text-and-files.md`
- Create: `docs/verification/PV-31.md`

- [ ] **Step 1: Write ADR 0003** in the layout of `docs/adr/0002-qr-pairing.md`:
      Context, Threat model (hostile peer, hostile HTML, hostile filename,
      user opening a received file), Options (approaches A/B/C of the spec plus
      RTF and multi-file), Decision (the spec's positions with the measured
      limits replacing the proposed ones, and the replaced PV-25 disk rule for
      files), Consequences, Follow-up tickets PV-31a and PV-31b with their
      acceptance criteria, Not measured (macOS, Linux, Android, iOS, browser).
- [ ] **Step 2: Write `docs/verification/PV-31.md`** in the layout of
      `docs/verification/PV-25.md`: acceptance table (ADR + scope → ADR 0003,
      owner approval pending; no auto-open → the Decision section and
      `writes_zone_identifier`; results and limits → the tables), the result
      tables from the scratch file, each with the command that produced it,
      and the prototype removal evidence (Task 5 steps 5–6).
- [ ] **Step 3: Format and diff** each doc:
      `pnpm exec biome format --write <file>`, then confirm the diff is
      whitespace only.
- [ ] **Step 4: Run `pnpm lint`.** Expected: `Checked N files`, no errors.
