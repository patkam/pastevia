# PV-31b verification — Single-File Send with Save on Windows

Date: 2026-12-22. Branch `pv-31b-single-file`, base `b5ca196`. Platform:
Windows 11 only (the owner's PC).

Spec: `docs/superpowers/specs/2026-12-22-pv-31b-single-file-design.md`.
Plan: `docs/superpowers/plans/2026-12-22-pv-31b-single-file.md`.
Decision: `docs/adr/0003-rich-text-and-files.md`.

## Acceptance criteria

| Criterion (ADR 0003, PV-31b)                                                                                                                                                         | Evidence                                                                                                                                                                    |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A file up to 25 MiB arrives                                                                                                                                                          | `largest_file_over_loopback`, `largest_file_through_go_relay`, `file_crosses_lan_and_relay`                                                                                 |
| It is saved only through the save dialog; nothing is written before Save                                                                                                             | `cancelled_save_writes_nothing`, `save_writes_once_and_drops`; real dialog: see Real dialog                                                                                 |
| 25 MiB + 1 byte is refused on both sides, by the receiver before any byte is stored                                                                                                  | `file_size_is_checked_first`; sender: `refuses_other_selections` (the same check with a small limit)                                                                        |
| A folder or several files are refused                                                                                                                                                | `refuses_other_selections`                                                                                                                                                  |
| Every name in the spike's table, `CONIN$.txt`, `COM¹.txt`, `LPT0`, `CON .txt`, `CLOCK$`, `U+200E`, an extension over 20 bytes, `desktop.ini` and the listed extensions are sanitized | `names_are_made_safe`, `safe_names_do_not_change_again`, `cutting_never_uncovers_a_bad_name`                                                                                |
| `report.theme.` and a name typed in the dialog get `.txt` too                                                                                                                        | `typed_name_is_made_safe`                                                                                                                                                   |
| A saved file carries `Zone.Identifier`                                                                                                                                               | `saved_file_has_content_and_zone`                                                                                                                                           |
| Clear, exit and the 10-minute timeout drop the bytes                                                                                                                                 | `clear_and_remove_return_the_charge`, `file_expires_after_ten_minutes`; exit: bytes exist only in process memory (by design, no test)                                       |
| A second held file, or a transfer past the share or the budget, is refused before any byte is stored                                                                                 | `second_file_is_refused_without_eviction`, `a_file_still_arriving_counts`, `one_file_per_peer`, `refused_reservation_rejects_before_storing`, `total_budget_caps_all_peers` |
| A peer from before PV-31 answers `unsupported_mime`                                                                                                                                  | `old_peer_refuses_a_file`                                                                                                                                                   |
| `save_file` takes no path; a second call while a dialog is open returns busy                                                                                                         | the command signature, `save_while_open_is_busy`, `second_dialog_is_busy`                                                                                                   |
| The timeout does not drop a file whose dialog is open; Clear waits for the dialog                                                                                                    | `open_dialog_delays_every_drop`                                                                                                                                             |
| A held file is not evicted                                                                                                                                                           | `files_are_never_evicted`                                                                                                                                                   |
| A saved file returns its charge                                                                                                                                                      | `done_returns_the_charge`                                                                                                                                                   |
| A name header over 255 bytes, past the transfer or not UTF-8 is refused                                                                                                              | `refuses_bad_headers`, `bad_file_header_is_malformed` (one length byte cannot state more than 255)                                                                          |
| A transfer's buffer capacity equals its size                                                                                                                                         | `file_buffer_is_exactly_the_transfer` (60,013 bytes; the reservation does not depend on the size)                                                                           |
| A stalled handshake does not delay another peer; a full quota evicts a random pending handshake                                                                                      | PV-31d tests: `stalled_handshakes_are_closed_at_the_deadline`, `full_gate_evicts_one_and_admits_the_new`, `eviction_is_not_always_the_oldest`                               |
| A failed stream write or rename leaves no file and keeps an existing one                                                                                                             | `failed_step_leaves_nothing`, `failed_rename_keeps_what_was_there`, `read_only_file_is_kept`, `missing_folder_fails`                                                        |
| A partial file gets its stream before any content                                                                                                                                    | `partial_is_marked_before_content`                                                                                                                                          |
| `cargo audit` passes                                                                                                                                                                 | see Gates                                                                                                                                                                   |

Each behavior test was run and seen failing before its implementation, by
assertion or, for new functions, as a compile error.

## Found in review and fixed

| Finding                                                                                      | Fix                                                           | Test (failed first)                                       |
| -------------------------------------------------------------------------------------------- | ------------------------------------------------------------- | --------------------------------------------------------- |
| After a lost link, the resend over the relay was refused for up to 20 s with "no room"       | A resend with the same id drops the unfinished transfer first | `resend_takes_over_a_dead_transfer`                       |
| A send that passed 60 s said the device was offline                                          | Its own message, also for images and formatted text           | `slow_content_send_does_not_claim_the_device_is_offline`  |
| Agreeing to replace a file whose name the rule changes kept the old file and said "saved"    | A fixed error; nothing is written                             | `confirmed_file_with_an_unsafe_name_is_not_half_replaced` |
| Cutting a long name could leave it empty or reserved (`CON`)                                 | The rule repeats until nothing changes                        | `cutting_never_uncovers_a_bad_name`                       |
| A name such as `%APPDATA%.txt` went into the dialog, where Windows may expand it (not tried) | `%` is shown as `_` in the suggested name                     | `suggested_name_has_no_environment_variable`              |
| "Saved" stayed on screen when the next file arrived                                          | The message names the saved file                              | UI test `saves by id and says so after the file is gone`  |

## Largest file

26,214,400 bytes, release build, both ends on this PC. The limit is 60 s.

| Path                       | Time   |
| -------------------------- | ------ |
| Loopback                   | 4.3 s  |
| Through the local Go relay | 14.9 s |

## Real dialog

On 2026-12-22 `copied_file_is_saved_with_the_dialog` passed: 1 passed, 27
bytes saved. The agent put a sample file with a Thai name on the clipboard with
`Set-Clipboard -LiteralPath`. The test read it, sent it over loopback and
opened the real dialog; the owner chose the folder and pressed Save. The saved
file had the same content and the stream
`[ZoneTransfer]\r\nZoneId=3\r\n`, and it left the list.

Two earlier runs stopped with `clipboard has no file`, because the clipboard
held only text. Ctrl+C in Explorer was therefore not covered, and the dialog
was opened from the test, not from the app window.

## Gates

Run on 2026-12-22 on the final code.

| Gate                                                              | Result                                           |
| ----------------------------------------------------------------- | ------------------------------------------------ |
| `pnpm lint`                                                       | exit 0 (1 older style hint)                      |
| `pnpm test`                                                       | 230 passed, lines 99.52%                         |
| `pnpm build`                                                      | exit 0                                           |
| `cargo fmt --check`                                               | exit 0                                           |
| `cargo clippy --all-targets -- -D warnings`                       | exit 0                                           |
| `cargo test`                                                      | 749 passed, 0 failed, 20 ignored                 |
| `cargo audit`                                                     | exit 0, 9 allowed warnings                       |
| `cargo cov`                                                       | lines 95.81%; passed on the third run, see below |
| `cargo tree -i rfd`                                               | used by `pastevia` only                          |
| `cargo test --lib through_go_relay -- --ignored`                  | 1 passed, against the real Go relay on this PC   |
| `cargo build` for `pastevia-proto` on wasm32                      | exit 0                                           |
| `cargo clippy` for `pastevia-proto` and `pastevia-wasm` on wasm32 | exit 0                                           |
| wasm browser test with ChromeDriver                               | 2 passed                                         |
| `gofmt -l .` and `go vet ./...`                                   | no output, exit 0                                |
| `go test -coverprofile`                                           | total 96.5%                                      |

`cargo cov` failed twice on tests this branch does not touch, each time a
different one: `deep_nesting_does_not_overflow` (see Not tested) and
`cancel_while_waiting`, which allows 50 ms for a port to be released and then
passed five times in a row.

## Not tested

- macOS, Linux, Android and iOS: not compiled or run. They answer
  `unsupported_mime` by design (`only_windows_takes_files` covers the Windows
  side here).
- The File and Save buttons in the running app, and a file copied with Ctrl+C
  in Explorer.
- Two real PCs and a real network; FAT32, exFAT and network drives.
- Whether Windows shows its "came from another computer" notice.
- `deep_nesting_does_not_overflow` (PV-31a) has a 5 s limit. It needs about
  1.7 s here, the same on base, and failed four times while the PC was
  slower. It passes in the runs above.
