# PV-31 — Rich text and file sharing spike: design

Date: 2026-12-16. Ticket: PV-31 (NFR-03). Depends on PV-25, PV-28.

## Intent

PV-31 is a spike. Its output is a decision, not a feature: an ADR that fixes
MIME types, sanitization, chunking and limits for rich text and files, and a
scope the owner approves before any of it is built. The ticket's acceptance
criteria:

- an ADR and a scope approved before implementation;
- no received file is ever opened automatically;
- real test results and real limits are recorded.

The owner handed the what and the how to the agent ("ตามแนะนำ"). Every
position below is the agent's call, for the owner to correct when reading the
ADR.

## Goals

- `docs/adr/0003-rich-text-and-files.md`: the decision, with the options
  rejected and why.
- `docs/verification/PV-31.md`: the numbers measured on the owner's Windows
  PC, each with the command that produced it, and the limits that follow.
- A scope for the follow-up build tickets (rich text, files), written so each
  can be planned without coming back to the owner.

## Non-goals

- No product code, no new IPC command, no UI change, no dependency added to
  `src-core/Cargo.toml` or `package.json` on `main`.
- No measurement on macOS, Linux, Android, iOS or the browser client. The ADR
  states the intended behaviour there and marks it **not measured**.
- No auto-sync of rich text or files. Manual send only, as with images.

## Anti-goals

- A received file opened, executed or previewed by Pastevia without a user
  action.
- A received file written outside a location the user picked, or written
  under a name the sender controls without sanitizing it (path separators,
  `..`, Windows reserved names, `:` alternate data streams).
- Received HTML rendered in the Pastevia webview.
- A peer able to make the receiver allocate without bound (the PV-25 rule
  carries over).

## Constraints

- AGENTS.md: Windows first; store only received text, encrypted, bounded,
  clearable; validate all external data; Tauri IPC allow-list; no code
  comments; no claims for platforms not run.
- The wire format stays `VERSION` 1: new content reuses `clipboard.chunk`
  (48 KiB chunks, base64 in JSON), each frame under the LAN `MAX_FRAME`
  (≈ 388 KiB) and the relay frame limit (512 KiB).
- PV-25's rule that received bytes never reach disk in plaintext conflicts
  with receiving a file at all. The ADR must replace that rule for files with
  an explicit one (written only on the user's Save, to the path they chose).
- `arboard` 3.7 (already a dependency) exposes `get().html()` and
  `get().file_list()` on Windows. No new clipboard dependency is needed to
  read either.

## Approaches

| Approach                                                                     | Trade-off                                                                                    | Verdict                                      |
| ---------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------- | -------------------------------------------- |
| A. Paper spike: ADR from reading only                                        | Cheapest; cannot meet "real test results and real limits"                                    | Rejected                                     |
| B. ADR plus a throwaway measurement prototype on Windows, kept out of `main` | Meets every criterion; prototype code is deleted, only the ADR and the verification doc land | **Agent's pick** (owner handed over the how) |
| C. ADR plus a first production slice (for example HTML send)                 | Delivers value sooner; builds before the scope is approved, against the first criterion      | Rejected                                     |

## Design

### What the prototype measures (Windows 11, owner's PC)

1. **HTML on the clipboard.** Copy from Chrome, Edge, Word and Excel; read
   with `arboard` `get().html()` and `get().text()`. Record: whether HTML is
   present, its size, the plain-text size, and whether the `CF_HTML` header
   (`StartFragment` offsets) comes back stripped or raw.
2. **Sanitization.** Run each sample through `ammonia` (candidate) with an
   allow-list of formatting tags only: no `script`, `style`, `iframe`,
   `object`, event attributes, `javascript:` or remote `src`/`href` schemes
   other than `https:`, and no remote images. Record output size, time, and
   what the sample loses visibly when pasted back into Word and a browser
   field.
3. **Files on the clipboard.** Copy one and several files in Explorer; read
   `get().file_list()`. Record paths returned and what happens for a folder.
4. **Chunked transfer cost.** Over loopback TLS with the existing
   `clipboard.chunk` code path, send 1, 10, 50 and 100 MiB payloads. Record
   time, peak receiver memory, and base64 overhead. Repeat 10 MiB through the
   local Go relay (`through_go_relay` style).
5. **Filename hostility.** A table of names (`..\a`, `CON.txt`, `a:b`,
   trailing dot, 300 characters, RTL override) and what the proposed sanitizer
   turns each into.
6. **Mark of the Web.** Write a received file with a `Zone.Identifier`
   stream and confirm Explorer shows the downloaded-file warning when it is
   opened by hand.

Prototype code lives under the session scratchpad or an `examples/` crate on
a throwaway branch, never merged. Each number in the verification doc names
the command that produced it.

### Positions the ADR will take unless a measurement contradicts them

- **Rich text:** HTML only (`text/html`), always sent together with its
  plain-text form. RTF is out. Limit set from measurement 1, proposed 1 MiB of
  HTML. The receiver previews the plain text only. Copy writes the sanitized
  HTML plus the plain text. History keeps the plain text only.
- **Files:** manual send of one file at a time; any type; the MIME is a label,
  never trusted. Limit set from measurement 4, proposed 100 MiB, with the
  receiver buffer bounded as in PV-25. The receiver shows name, size and
  sender, and a Save button that opens a native save dialog. Nothing is
  written before Save; the bytes are held in memory and dropped on clear,
  exit or after a timeout. Saved files get a `Zone.Identifier` stream.
  Folders and multiple files are refused with a fixed message.
- **Peers without support** answer `unsupported_mime`; the sender shows a
  fixed "device does not support this type" message.

### Follow-up tickets the ADR will propose

- PV-31a: HTML rich text, Windows send and receive.
- PV-31b: single-file send and receive with Save, Windows.
- Other platforms later, each its own ticket.

## Left to the builder

- The exact prototype layout and harness.
- Which `ammonia` settings reach the allow-list above.

## Calls made by the agent (not decided by the owner)

- Approach B.
- HTML only; RTF out.
- Files held in memory until Save, never auto-written, never auto-opened.
- Proposed limits 1 MiB HTML and 100 MiB per file, to be replaced by measured
  values.
- `ammonia` as the sanitizer candidate (a dependency only in the prototype).
