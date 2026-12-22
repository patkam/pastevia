# PV-31a verification — Rich Text on Windows

Date: 2026-12-22. Branch `pv-31a-rich-text`, base `7b73c88`. Platform:
Windows 11 only (the owner's PC).

Spec: `docs/superpowers/specs/2026-12-18-pv-31a-rich-text-design.md`.
Plan: `docs/superpowers/plans/2026-12-18-pv-31a-rich-text.md`.
Decision: `docs/adr/0003-rich-text-and-files.md`.

## Acceptance criteria

| Criterion (ADR 0003, PV-31a)                                                                  | Evidence                                                                                                                          |
| --------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------- |
| A Chrome copy of the Wikipedia sample arrives, and Copy writes HTML and plain text            | `clipboard_round_trip`, run by hand; see Real clipboard                                                                           |
| Text, bold, links, lists and tables are kept                                                  | `keeps_bold_links_lists_and_tables`, `rich_text_crosses_lan_and_relay` (hand-written HTML)                                        |
| The receive path links no HTML parser                                                         | `cargo tree -p pastevia-rich`                                                                                                     |
| A declared size over 1 MiB is refused before any byte is stored                               | `rich_size_over_1_mib_is_too_large`                                                                                               |
| Each limit plus one is refused with `malformed`                                               | `refuses_past_each_limit`, `bad_rich_transfer_is_malformed_and_returns_its_charge`                                                |
| Array form, unknown field, duplicate key, wrong `kind`, misplaced `list` or `row` are refused | `refuses_wrong_shapes`                                                                                                            |
| Cells out of order and a repeated table id are refused; missing cells are not filled in       | `refuses_tables_out_of_order`, `missing_cells_are_not_filled_in`                                                                  |
| Links that are not public `https` lose the link and keep the text                             | `keeps_only_public_https_links`, `parse_cleans_text_and_links`                                                                    |
| An IDN host is shown in punycode                                                              | `shows_idn_hosts_in_punycode`                                                                                                     |
| A link that grows past 2 KiB is dropped                                                       | `drops_a_link_that_grows_past_2_kib`                                                                                              |
| Hidden and control characters are removed from text and targets                               | `removes_hidden_and_control_characters`, `cleans_targets`                                                                         |
| Emoji with ZWJ and VS16, the Scotland flag and a text-style selector survive                  | `keeps_emoji_flags_and_one_selector`                                                                                              |
| Stray tag characters and a second selector are removed                                        | `removes_stray_tags_and_extra_selectors`                                                                                          |
| `<script>`, `&` and `'` in a link are escaped in the generated HTML                           | `html_escapes_text_and_links`                                                                                                     |
| The worst case generates under 1 MiB or falls back, in under 100 ms                           | `generation_stops_past_1_mib`, `html_past_1_mib_is_held_without_html`, `worst_case_is_fast` (release build, run by hand: 26.7 ms) |
| Clipboard HTML over 1 MiB is sent as plain text                                               | `refuses_html_over_1_mib`, `outgoing_falls_back_to_plain_text`                                                                    |
| History holds plain text only, cut to 64 KiB                                                  | `history_gets_plain_text_cut_to_64_kib`                                                                                           |
| An older peer answers `unsupported_mime` and the sender shows the fixed message               | `old_peer_answers_unsupported_mime`, and the UI test `explains device does not support formatted text`                            |
| `cargo audit` passes                                                                          | see Gates                                                                                                                         |

Each behavior test was run and seen failing before its implementation, by
assertion or, for new functions, as a compile error.

## Found in review and fixed

| Finding                                                                                                                                                          | Fix                                                                                                                                             | Test                                                                                                                                                                   |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A hostile page could exhaust the sender's memory: 1 MiB of runs sharing one link passed 1,500 MiB, and 53 KB of unclosed tags made 8 million nodes in the parser | HTML is parsed in small steps with a node budget and the 5 s limit; only `href`, `style` and `hidden` are kept; the walk stops past 10,000 runs | `stops_when_the_parser_multiplies_nodes`, `only_used_attributes_reach_the_tree`, `stops_at_the_deadline`, `walk_stops_past_10_000_runs`, `long_targets_are_not_copied` |
| Rows copied without their `<table>`, as Excel is expected to write them, became one line                                                                         | Such a fragment is parsed inside a table                                                                                                        | `rows_without_their_table_stay_a_table`                                                                                                                                |
| Indentation kept by the sender was lost on paste                                                                                                                 | Leading and repeated spaces are written as `&nbsp;`, tabs as `&emsp;`                                                                           | `repeated_and_leading_spaces_survive_outside_pre`                                                                                                                      |
| The plain text fallback read the clipboard again after up to 5 s, so it could send something copied later                                                        | The text is read before the conversion starts                                                                                                   | `fallback_sends_the_text_from_the_press`                                                                                                                               |

Release measurements of the fixed converter, nine inputs of about 1 MiB:
at most 60 MiB of heap and 5.0 s.

## Real clipboard

On 2026-12-22 the agent copied the lead and the first seven sections of
Wikipedia "Clipboard (computing)" in Chrome. The test read
it, sent it over loopback, and wrote the result back. It was then pasted into
a `contenteditable` box in Chrome.

|                     | Chrome copy | After Copy | Pasted   |
| ------------------- | ----------- | ---------- | -------- |
| HTML characters     | 128,515     | 24,016     |          |
| Links               | 143         | 140        | 140      |
| List items          | 5           | 5          | 5        |
| Tables, rows, cells | 1, 7, 12    | 1, 7, 12   | 1, 7, 12 |
| `<b>` tags          | 1           | 13         | 13       |

The selection held two links without text and one that is not `https`, which
matches the three lost links. Bold from header cells and styles is written as
`<b>`, so there are more tags. The JSON form was 28,789 bytes and took 87 ms
to convert in a debug build.

## Gates

Run on 2026-12-22 on the final code.

| Gate                                                              | Result                                         |
| ----------------------------------------------------------------- | ---------------------------------------------- |
| `pnpm lint`                                                       | exit 0 (1 older style hint)                    |
| `pnpm test`                                                       | 219 passed, lines 99.49%                       |
| `pnpm build`                                                      | exit 0                                         |
| `cargo fmt --check`                                               | exit 0                                         |
| `cargo clippy --all-targets -- -D warnings`                       | exit 0                                         |
| `cargo test`                                                      | 701 passed, 0 failed, 17 ignored               |
| `cargo audit`                                                     | exit 0, 9 allowed warnings                     |
| `cargo cov`                                                       | lines 96.28%                                   |
| `cargo tree -p pastevia-rich -e normal`                           | no HTML parser                                 |
| `cargo test --lib through_go_relay -- --ignored`                  | 1 passed, against the real Go relay on this PC |
| `cargo build` for `pastevia-proto` on wasm32                      | exit 0                                         |
| `cargo clippy` for `pastevia-proto` and `pastevia-wasm` on wasm32 | exit 0                                         |
| wasm browser test with ChromeDriver                               | 2 passed                                       |
| `gofmt -l .` and `go vet ./...`                                   | no output, exit 0                              |
| `go test -coverprofile`                                           | total 96.5%                                    |

## Not tested

- Excel, Word and Edge as sources. The shape of an Excel copy is assumed.
- Two real machines, and a relay over the internet.
- macOS, Linux, Android and iOS.

## Accepted limits

- Cells are separated by line feeds in the plain text form.
- Row and column spans, and the structure of tables or lists inside a cell,
  are lost.
- A parser panic would close the app in a release build. No input that
  causes one is known.
