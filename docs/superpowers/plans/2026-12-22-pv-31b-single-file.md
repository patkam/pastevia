# PV-31b Single-File Send with Save Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Send one file of up to 25 MiB between Windows PCs and write it to
disk only through the save dialog.

**Architecture:** A file travels through the existing chunk path as one more
MIME type, with its name packed in front of the content. The receiver holds
it in the existing store under the PV-31d budget. `save_file` opens the
native dialog from Rust and writes a marked partial file that is renamed at
the end.

**Tech Stack:** Rust 2024, `arboard`, `rfd` 0.18 (Windows only, default
features off), `windows-sys`; React/TS.

**Spec:** `docs/superpowers/specs/2026-12-22-pv-31b-single-file-design.md`
and `docs/adr/0003-rich-text-and-files.md` (section Files, ticket PV-31b)

## Global Constraints

- BASE: `b5ca196`. Branch `pv-31b-single-file`. No commit before phase 7;
  each task is recorded as `BASE..working-tree`.
- MIME type `application/octet-stream`. Limit 25 MiB (26,214,400 bytes) for
  length byte, name and content together.
- One file per peer, 10 minutes after arrival, one save dialog at a time.
- Sanitized names are at most 200 bytes; a kept extension at most 20 bytes.
- The stream is exactly `[ZoneTransfer]\r\nZoneId=3\r\n`.
- No IPC command takes or returns a path. No "Open" anywhere.
- No comments in code (AGENTS.md). New dependency: only `rfd`.
- File names, paths and contents never appear in `Debug` output or errors.
- Coverage stays at or above 95% lines in `src-app`, `src-core` and `relay`.
- Run Rust commands from `src-core/`.

## Review Focus

- A Thai or emoji name longer than 255 bytes: arrives cut on a character
  boundary with its extension (Task 1).
- An empty file: sent, held and saved as an empty file (Tasks 1 and 4).
- A file locked by another program, or deleted after the copy: a fixed error
  and no send (Task 2).
- An image sent while a large file waits: the image is refused, the file
  stays and other peers are unaffected (Task 3).
- Save over an existing read-only file, or into a folder that disappeared: a
  fixed error, no partial file, and the held file can be saved again
  (Tasks 4 and 5).

---

### Task 1: Names and packing

**Files:**

- Create: `src-core/src/files.rs`
- Modify: `src-core/src/lib.rs` (module), `src-core/rich/src/clean.rs` and
  `src-core/rich/src/lib.rs` (`is_ignorable` becomes public)

**Interfaces:**

```text
pub const MAX_NAME: usize = 200;
pub fn safe_name(raw: &str) -> String
pub fn pack(name: &str, content: &[u8]) -> Vec<u8>
pub struct ReceivedFile { pub name: String, .. }   (Debug prints the size only)
impl ReceivedFile {
    pub fn unpack(bytes: Vec<u8>) -> Result<Self, Reason>
    pub fn content(&self) -> &[u8]
}
```

- [ ] **Step 1: Write the failing tests** in `files.rs`:
  - `names_are_made_safe`, a table: the ten spike cases in
    `docs/verification/PV-31.md`; `CONIN$.txt`, `COM¹.txt`, `LPT0`,
    `CLOCK$`, `CON .txt` and `con.tar.gz` get a `_` prefix; U+200E is
    removed; `desktop.ini`, `Desktop.INI.` and one name for each listed
    extension in mixed case get `.txt`; `report.theme.` becomes
    `report.theme.txt`; 300 `a` with a 21-byte extension is cut to 200
    bytes; 100 Thai letters with `.pdf` stay valid UTF-8, at most 200 bytes,
    ending in `.pdf`; a cut that leaves a trailing space, dot or `.lnk` is
    made safe again.
  - `safe_names_do_not_change_again`: `safe_name(safe_name(x))` equals
    `safe_name(x)` for the whole table.
  - `packs_and_unpacks`: name and content return, also for empty content.
    The content's buffer is the transfer's own buffer, not a copy.
  - `refuses_bad_headers`: a length past the end, a name that is not UTF-8
    and zero bytes are `Malformed`.
  - `received_name_is_made_safe`: a packed `..\CON.txt` unpacks as
    `_CON.txt`.
- [ ] **Step 2: Run** `cargo test --lib files::`. Expected: compile error,
      `safe_name` missing.
- [ ] **Step 3: Implement.** Order in `safe_name`: last component, drop
      control and ignorable characters, replace, trim, `file` when empty,
      reserved prefix, cut, trim, then the Explorer list with a second cut.
      The Explorer list is one constant. `pack` calls `safe_name`.
- [ ] **Step 4: Run** `cargo test --lib files::`. Expected: PASS.

### Task 2: Protocol and sender

**Files:**

- Modify: `src-core/proto/src/mime.rs`, `src-core/src/{picture,sync,clipboard,commands}.rs`,
  `src-core/src/clipboard/system.rs`, `src-core/src/files.rs`

**Interfaces:**

```text
Mime::File                          ("application/octet-stream")
pub const MAX_FILE_BYTES: usize = 25 * 1024 * 1024;
Clipboard::read_files(&mut self) -> Result<Vec<PathBuf>, ClipboardError>
                                    (default NotSupported; Windows only)
pub fn read_file_from(cb: &mut impl Clipboard) -> Result<Vec<u8>, String>
pub fn file_target(peers: &Peers, id: &str) -> Result<(), String>
pub fn file_label(e: SendError) -> &'static str
```

Fixed messages: `clipboard has no file`, `only one file can be sent`,
`file exceeds 25 MiB`, `file cannot be read`,
`files not supported on this device`, `files are not sent to a web browser`,
`device has no room for the file`, `device does not support files`,
`file refused`.

- [ ] **Step 1: Write the failing tests**:
  - proto `file_size_is_checked_first`: a chunk declaring 26,214,401 bytes is
    `TooLarge`; 26,214,400 is accepted.
  - commands `reads_one_file`: a temporary file comes back packed under its
    name; an empty file works.
  - commands `refuses_other_selections`: no files, two files, a folder, a
    missing file, a file whose packed size is 25 MiB + 1 and a clipboard
    without file support each give their fixed message. The size limit is a
    parameter of an inner function so the test needs no 25 MiB file.
  - commands `file_is_not_sent_to_web`.
  - sync `file_labels`: each reason gives its message, and each message
    after a refusal is in `FINAL`.
  - sync `old_peer_refuses_a_file`: a peer that answers `unsupported_mime`
    gives `device does not support files`.
- [ ] **Step 2: Run** `cargo test`. Expected: compile error, `Mime::File`
      missing.
- [ ] **Step 3: Implement.** Check the metadata, then read with
      `take(limit + 1)`, so a file that grows is still refused.
- [ ] **Step 4: Run** `cargo test`. Expected: PASS.

### Task 3: Holding a file

**Files:**

- Modify: `src-core/src/{budget,transport,sync}.rs`

**Interfaces:**

```text
Budget::charge_file(self: &Arc<Self>, peer: Fingerprint, size: u64) -> Option<Charge>
Space::Unsupported
reserve: impl Fn(Uuid, Mime, u64) -> Space       (was Fn(Uuid, u64))
Delivery::File { id: Uuid, file: ReceivedFile, charge: Charge }
pub const FILE_TTL: Duration = Duration::from_secs(600);
pub struct FileInfo { pub id: u64, pub from: String, pub name: String, pub size: u64 }
Sink::accept_file(..)
Images::files(&self) -> Vec<FileInfo>
Images::remove_file(&self, id: u64) -> Result<(), &'static str>
Images::expire(&self, id: u64)
Images::begin_save(self: &Arc<Self>, id: u64) -> Result<Saving, &'static str>
Saving::{name(&self) -> &str, content(&self) -> &[u8], done(self)}
pub const SAVE_BUSY: &str = "a save dialog is already open";
```

Dropping `Saving` closes the dialog state: the file stays, unless it was
cleared, deleted or expired meanwhile. `done` drops the file.

- [ ] **Step 1: Write the failing tests**:
  - budget `one_file_per_peer`: a second `charge_file` is `None` while the
    first is alive and succeeds after it drops; another peer is unaffected.
  - transport `file_arrives_whole`: content of 2 chunks is delivered; the
    buffer's capacity equals the declared size.
  - transport `unsupported_file_is_refused`: `Space::Unsupported` on chunk 0
    answers `unsupported_mime`.
  - sync `second_file_is_refused_without_eviction`: `too_large`, and the
    peer's images stay. The same while the first file is still arriving.
  - sync `files_are_never_evicted`: with a 24 MiB file held, a 2 MiB image
    from that peer is refused; one from another peer is accepted.
  - sync `file_evicts_own_images_only`.
  - sync `file_expires_after_ten_minutes`, with paused time: present at 599
    s, gone at 601 s with its charge returned.
  - sync `open_dialog_delays_every_drop`: `expire`, `remove_file` and
    `clear` during `begin_save` hide the file and keep its charge; dropping
    `Saving` returns the charge.
  - sync `cancelled_save_keeps_the_file`, `done_returns_the_charge`,
    `second_dialog_is_busy` (same file and another file),
    `resent_file_is_kept_once`.
  - sync `only_windows_takes_files`: `Sink::space` for `Mime::File` is
    `Unsupported` when not on Windows and `Charged` on Windows.
- [ ] **Step 2: Run** `cargo test`. Expected: compile error, `charge_file`
      missing.
- [ ] **Step 3: Implement.** `Usage` gets a `file` flag and `Charge` returns
      it. `Kept::File` holds the content in an `Arc`, plus `open` and `gone`
      flags. `accept_file` starts a `tokio` timer for `expire`.
- [ ] **Step 4: Run** `cargo test`. Expected: PASS.

### Task 4: Writing the saved file

**Files:**

- Modify: `src-core/src/files.rs`, `src-core/Cargo.toml`
  (`Win32_Storage_FileSystem`)

**Interfaces (Windows only):**

```text
pub fn write_saved(chosen: &Path, content: &[u8]) -> Result<(), &'static str>
```

Fixed messages: `file cannot be saved there` and
`a file with the safe name already exists`.

- [ ] **Step 1: Write the failing tests**, each in its own temporary folder,
      each ending with a check that no `.pastevia-partial` file is left:
  - `saved_file_has_content_and_zone`: content matches, also when empty, and
    `<file>:Zone.Identifier` holds the exact stream.
  - `partial_is_marked_before_content`: an inner function takes a step
    callback; at the first step the partial file has the stream and 0 bytes
    of content.
  - `replaces_a_confirmed_file`.
  - `typed_name_is_made_safe`: `a.url` and `report.theme.` are saved with
    `.txt`.
  - `changed_name_never_overwrites`: with `a.url.txt` present, choosing
    `a.url` fails and the old content stays.
  - `failed_rename_keeps_the_old_file`: the target is read-only, then a
    folder; both fail and stay as they were.
  - `failed_stream_leaves_nothing`: the callback returns an error at the
    stream step.
  - `missing_folder_fails`.
- [ ] **Step 2: Run** `cargo test --lib files::`. Expected: compile error,
      `write_saved` missing.
- [ ] **Step 3: Implement.** `create_new` on a random UUID name, write the
      stream, write the content, `sync_all`, then rename. An unchanged name
      uses `std::fs::rename`; a changed one uses `MoveFileExW` without
      `MOVEFILE_REPLACE_EXISTING`. Any error removes the partial file.
- [ ] **Step 4: Run** `cargo test --lib files::`. Expected: PASS.

### Task 5: Commands

**Files:**

- Modify: `src-core/src/{commands,lib}.rs`, `src-core/build.rs`,
  `src-core/capabilities/default.json`, `src-core/Cargo.toml` (`rfd`)

**Interfaces:**

```text
pub fn save_with(images: &Arc<Images>, id: u64,
                 ask: impl FnOnce(&str) -> Option<PathBuf>) -> Result<bool, String>
#[tauri::command] send_file(id: String) -> Result<(), String>
#[tauri::command] list_files() -> Vec<FileInfo>
#[tauri::command] save_file(id: u64) -> Result<bool, String>   (false: cancelled)
#[tauri::command] remove_file(id: u64) -> Result<(), String>
```

- [ ] **Step 1: Write the failing tests** in `commands.rs`:
  - `save_writes_once_and_drops`: `ask` gets the safe name; the file is
    written and leaves the list.
  - `cancelled_save_writes_nothing`: `ask` returns `None`; result `false`,
    folder empty, file still listed.
  - `failed_save_keeps_the_file`: the folder is missing; the error is fixed
    and a second save succeeds.
  - `save_while_open_is_busy`: a call from inside `ask` returns `SAVE_BUSY`.
  - lib `file_commands_are_allowed`, or the existing permission test
    extended, if one exists.
- [ ] **Step 2: Run** `cargo test`. Expected: compile error, `save_with`
      missing.
- [ ] **Step 3: Implement.** `save_file` runs on a blocking thread and passes
      `rfd::FileDialog::new().set_file_name(name).set_parent(&window)
.save_file()` as `ask`. On other platforms it returns
      `files not supported on this device`.
- [ ] **Step 4: Run** `cargo test`, then
      `cargo clippy --all-targets -- -D warnings`. Expected: both clean.

### Task 6: Interface

**Files:**

- Modify: `src-app/{App,Pairing,Incoming}.tsx`, `src-app/i18n.ts`,
  `src-app/platform.ts`, `src-app/vite-env.d.ts`, `vite.config.ts`, tests

`richTextFor` and `__RICH_TEXT__` become `windowsFor` and `__WINDOWS__`,
because both buttons follow the same rule.

- [ ] **Step 1: Write the failing tests**:
  - The "File" button calls `send_file` with the device id, is disabled for
    a web device, an unreachable device and while sending, and is absent when
    not on Windows.
  - The file list shows name, size and sender, has Save and delete, and no
    control named Open. It is absent when empty.
  - Save calls `save_file` with only the id. `true` shows "saved", `false`
    shows nothing, an error shows its message. The buttons are disabled
    while the dialog is open.
  - Every fixed message of Tasks 2 to 5 has a Thai and an English text.
- [ ] **Step 2: Run** `pnpm test`. Expected: FAIL.
- [ ] **Step 3: Implement** with the existing list and button styles.
- [ ] **Step 4: Run** `pnpm test`, `pnpm lint` and `pnpm build`. Expected:
      all pass.

### Task 7: Real runs, documents and gates

**Files:**

- Create: `docs/verification/PV-31b.md`

- [ ] **Step 1:** Add `#[ignore]` tests: a file near 25 MiB over loopback and
      through the local Go relay, printing the time; both must finish inside
      60 s. Run them in release mode.
- [ ] **Step 2:** Add an `#[ignore]` test that reads one file from the real
      clipboard, sends it over loopback and saves it with the real dialog.
      It needs the owner: copy a file in Explorer, then press Save. Check the
      stream with `Get-Item -Stream *`. It does not change the clipboard.
- [ ] **Step 3:** Run every command in `AGENTS.md`, `through_go_relay`,
      `cargo audit` and `cargo tree -i rfd`. Record each result.
- [ ] **Step 4:** Map every ADR criterion to its test. The handshake and
      quota criteria point to the PV-31d tests, which run again here. List
      what was not tested, format the documents and run `pnpm lint`.
