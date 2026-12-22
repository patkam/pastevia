# PV-31b Single-File Send with Save Design

Status: design approved by the owner on 2026-12-22.

ADR 0003 (`docs/adr/0003-rich-text-and-files.md`, section Files and the
PV-31b follow-up ticket) is the authority for limits, the name rule, the save
rule and the acceptance criteria. This document records how it is built and
the points the ADR left open.

## Why

The owner wants to move one file between two Windows PCs the way text and
images move today, without a received file ever running, opening or reaching
the disk unasked.

## Goals

- Copy one file in Explorer, press "File" beside a device, and save it on the
  other PC through the Windows save dialog.
- A received file stays in memory until Save, and Windows treats the saved
  file as downloaded from the internet.

## Non-goals

- Several files, folders, drag and drop, a file picker, resuming a transfer.
- Opening, previewing or scanning a file.
- Files on anything but Windows, or to and from the browser client.
- Faster chunks or files over 25 MiB (PV-31c).

## Approaches

1. **`rfd` 0.18 for the save dialog, called from Rust, Windows only
   (chosen).** One new dependency; no IPC surface.
2. `GetSaveFileNameW` through `windows-sys`. No new dependency, but our own
   `unsafe` code to keep. Rejected.
3. `tauri-plugin-dialog`. Uses `rfd` inside, and adds a plugin with IPC
   permissions nothing needs. Rejected.

## Parts

- **Protocol**: a fourth MIME type, `application/octet-stream`, with a 25 MiB
  limit checked in the chunk decoder. No new payload field.
- **`src-core/src/files.rs`**: the name rule, packing and unpacking, reading
  the one file to send, and writing the saved file.
- **Receiver**: a file is held next to images and rich text, in the same
  store and under the same budget.
- **IPC**: `send_file(id)`, `list_files()`, `save_file(id)`,
  `remove_file(id)`. None takes or returns a path.
- **UI**: a "File" button for each device on Windows, and a list of received
  files with name, size, sender, Save and delete.

## Decisions on points the ADR left open

- **Layout.** One byte with the length of the name, the name in UTF-8, then
  the content. A name over 255 bytes cannot be written in this form. A name
  that runs past the transfer or is not UTF-8 is `malformed`.
- **Size.** The 25 MiB limit covers the length byte and the name, because one
  peer's share of the budget is exactly 25 MiB. A file of exactly 25 MiB is
  therefore refused by the sender.
- **Name.** The sender applies the name rule before sending, so a long name
  fits. The receiver applies it again and never trusts the sender. The rule
  gives the same result when applied twice.
- **One file per peer.** The budget counts a file from its first chunk, so
  two transfers at once cannot both be held. A second file is refused before
  anything is evicted for it.
- **Resending after a lost link.** When the same peer starts a transfer with
  the id of its unfinished file, the unfinished one is dropped first. Without
  this, a switch from LAN to the relay is refused until the dead link times
  out, up to 20 s later (added after review).
- **Slow networks.** A send that passes 60 s says so instead of reporting the
  device as offline. 25 MiB needs about 3.5 Mbit/s (added after review).
- **Eviction.** A new file may push out its own peer's images and rich text,
  as any transfer may. Nothing pushes out a file.
- **While the dialog is open.** The file cannot time out or be deleted.
  Clear, delete and the 10-minute limit hide it from the list and drop it
  when the dialog closes. If the user presses Save there, it is still saved.
- **Overwriting.** Windows asks before replacing a file with the name the
  user chose. When the name rule changes that name (`a.url` becomes
  `a.url.txt`), the user never confirmed the new one, so an existing file is
  kept and a fixed error is shown. The same error is shown when the file the
  user agreed to replace has a name the rule changes.
- **Other platforms.** They answer `unsupported_mime` to the first chunk and
  hold nothing, because they have no way to save.
- **History and Auto Sync.** Files are in neither.

## Accepted limits

- If the app is killed while saving, a `.pastevia-partial` file may stay. It
  carries `Zone.Identifier` and no program opens it.
- A drive without alternate streams (FAT32, exFAT) cannot take a saved file;
  the user sees a fixed error and can choose another folder.
- A file held for 10 minutes is gone, and the sender is not told.
- macOS, Linux, Android and iOS behavior is not tested on those systems.
