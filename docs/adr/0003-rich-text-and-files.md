# ADR 0003 — Rich text and file sharing

- Status: accepted, 2026-12-17 (owner approval after seven security
  reviews; proposed 2026-12-16 in the PV-31 spike).
- Requirement: NFR-03 (limits per `mimeType`, chunking for large content)
- Amends the PV-25 image design: its rule that received bytes never reach
  disk is replaced, for files only, by the Save rule below.
- Evidence: `docs/verification/PV-31.md` (Windows 11 only).

## Context

Pastevia sends plain text (64 KiB, `clipboard.sync`) and PNG/JPEG images
(10 MiB, `clipboard.chunk`, 48 KiB chunks). The owner wants to know what it
would take to send rich text and files, and on what terms. PV-31 measured
the Windows clipboard, the existing chunk path and the Go relay with a
throwaway prototype; the prototype was deleted.

## Threat model

- **Hostile peer.** A paired device, or one whose key was stolen, sends
  content built to harm the receiver: oversized or endless transfers,
  active HTML, a file name that escapes the save folder, an executable
  disguised as a document.
- **Hostile HTML.** Copied web content carries scripts, event handlers,
  tracking images, `javascript:` links and the source page address.
- **The user's own click.** A received file is opened by the user later.
  Pastevia cannot vet it, so it must make sure Windows still treats it as
  coming from elsewhere.
- Out of scope: content the user chooses to copy on their own device.

## Options

| Option                                                        | Trade-off                                                                                                                 | Verdict                  |
| ------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------- | ------------------------ |
| Send HTML; the receiver sanitizes it (`ammonia`)              | Least new format; five reviews broke the receiver-side parser every time (quadratic time, 508 KB to 496 MB)               | Rejected after review    |
| Structured form built by the sender from its own HTML         | A small new format; the receiver parses a flat, bounded JSON schema and never runs an HTML parser                         | **Chosen** for rich text |
| RTF                                                           | A second parser for little gain: browsers do not put RTF on the clipboard; Word does but is not on the owner's PC to test | Rejected                 |
| Render received HTML in the Pastevia window                   | Shows formatting; puts hostile markup into the webview that holds the IPC bridge                                          | Rejected                 |
| One file per send, held in memory until the user presses Save | Nothing reaches disk unasked; memory bounded by the size limit                                                            | **Chosen** for files     |
| Several files or a folder per send                            | Needs an archive format and a per-entry name check; `file_list()` returns a folder as one path with no contents           | Rejected for now         |
| Write received files to a Downloads folder on arrival         | Familiar; writes a sender-chosen file to disk with no user action, against "no auto-open, store only received text"       | Rejected                 |

## Decision

### Rich text

- **No HTML crosses the wire.** Five security reviews showed that a
  receiver parsing a peer's HTML with a browser-grade parser (html5ever,
  inside `ammonia`) can always be pushed into quadratic time or huge output
  under any tag cap (measurements in `docs/verification/PV-31.md`, "Worst-case
  sanitizing"). So the receiver never parses HTML from a peer.
- **Sender.** It reads the HTML fragment with `arboard` `get().html()`.
  `arboard` strips the `CF_HTML` header, so the `SourceURL:` line (the page
  address) is normally not read; the raw clipboard format must not be read
  instead. When the header is malformed `arboard` can return it as well, so
  HTML that still carries a header is refused and the plain text is sent
  (changed on 2026-12-22, PV-32 N7). It converts the fragment into the structured form below, in
  Rust, off the UI thread. Raw HTML over 1 MiB, or a conversion that does
  not fit the limits, is sent as plain text instead (`clipboard.sync`,
  64 KiB) with a notice. The conversion parses only the user's own
  clipboard; a hostile page can at worst slow that one send.
- **Structured form** (`mimeType: "application/vnd.pastevia.rich+json"`):
  UTF-8 JSON, parsed with `serde` and `deny_unknown_fields`, flat, with no
  recursive types:

```text
{ "v": 1,
  "blocks": [
    { "kind": "p" | "h1".."h6" | "quote" | "pre" | "li" | "cell",
      "list": "ul" | "ol",            (li only)
      "level": 0..3,                  (li only)
      "row": 0..99, "col": 0..19,     (cell only; cells of one table are
      "table": 0..49,                  consecutive blocks with one table id)
                                      (cells of a table: (row, col) strictly
                                       increasing row by row; each table id
                                       used once, ids increasing; missing
                                       cells are not filled in)
      "runs": [ { "text": "...", "b": true, "i": true, "u": true, "s": true,
                  "code": true, "href": "https://..." } ] } ] }
```

It carries what the Wikipedia measurement kept (text, paragraphs,
headings, bold, italic, links, lists, tables) and nothing it dropped
(images, styles, superscripts).

- **Limits, checked by the receiver.** Declared `size` at most 1 MiB,
  refused in the chunk decoder (`too_large`) before any byte is stored.
  After parsing: at most 2,000 blocks and 10,000 runs; at most 256 KiB of
  text in total; each `href` at most 2 KiB and 64 KiB of `href` in total,
  both measured after re-serializing (percent-encoding can triple a URL:
  2,054 bytes became 6,134 in review). The counts are checked after
  parsing, not during it; the parse itself is bounded by the 1 MiB input
  (the review parsed 87,377 runs from 1 MiB in 13 ms; memory computed at
  about 5 MB, not measured). Only the JSON object form is accepted: the
  types use a hand-written `Deserialize` that visits maps only, because a
  derived one also accepts arrays in place of objects. `serde_json`'s
  nesting limit is never reached because the schema has depth 4. Anything
  outside the schema or the limits is refused with `malformed`.
- **Links.** Each `href` is parsed with the `url` crate and kept only if its
  scheme is `https`, it has a domain host (not an IP literal, so
  `https://0x7f.1/` and `https://192.168.1.1/` are refused), whose name, after one trailing dot is
  removed, has at least two labels and is neither `localhost` nor under
  `.localhost`, and no userinfo; it is re-serialized from the parsed form,
  host in punycode. These checks are a convenience, not a defence: a public
  name can still resolve to a private address (`127.0.0.1.nip.io`), and
  nothing stops that short of resolving the name, which the receiver does
  not do. The defence is that the target is shown before Copy. Otherwise the run keeps its text and loses the link.
- **Characters.** Text: every `Bidi_Control` character (U+061C, U+200E,
  U+200F, U+202A–U+202E, U+2066–U+2069), U+200B, U+2060, U+FEFF, U+E0001,
  the C0 controls except tab, line feed and carriage return (U+0000 and the
  rest), U+007F and the C1 controls U+0080–U+009F are removed. ZWJ
  (U+200D) stays. Tag characters U+E0020–U+E007F stay only inside a
  well-formed flag sequence (U+1F3F4, then 1 to 7 tag letters or digits,
  then U+E007F) and are removed elsewhere; a variation selector
  (U+FE00–U+FE0F, U+E0100–U+E01EF) stays only directly after a character
  that is not itself a variation selector, so at most one per base. Without
  this, tag characters and the supplementary selectors can carry a whole
  hidden message, and what Copy writes would no longer be what the user
  saw. Link targets: every `Default_Ignorable_Code_Point`
  is removed.
- **Receiver output.** Rust builds the HTML it writes to the clipboard from
  the parsed blocks: a fixed tag per block and per flag, text and `href`
  escaped (`& < > " '`; the `url` crate leaves `'` unencoded in paths and
  fragments, so escaping it is required), each link written once per run;
  a table is written with only the cells present. The output size is
  therefore bounded by the input (at most 6 bytes per text byte for
  escaping plus a fixed amount per block and run, under 8 MiB for a 1 MiB
  input); generation stops and falls back to plain text when it passes
  1 MiB. The plain text is the runs joined, blocks separated by newlines.
  Nothing here is recursive, and no parser for HTML is linked into the
  receive path.
- **Shown and copied.** The UI shows the derived plain text and lists every
  link target next to it, so what Copy writes is what the user saw. Copy
  writes the generated HTML with that plain text. Parsing, generating and
  Copy run in Rust; nothing but the plain text and the link list crosses
  IPC. History stores the plain text only, cut to 64 KiB (`MAX_TEXT_BYTES`)
  on a character boundary.
- **Shared list and history (added 2026-12-22, PV-32a).** Received texts and
  rich text share one list of 50, not counting favourites, and the history
  file follows that list. When it is full, the item removed is the oldest one
  of the device that holds the most, counting the arriving item. A device that
  sends without limit therefore pushes out its own items once it holds as many
  as any other device; with two devices each keeps at least 25. Devices are
  told apart by the ID from the inner TLS session, not by name, and that ID is
  stored inside the encrypted history row. Rows written before this change
  carry no ID and count together as one device until they expire, so a flood
  can still remove some of them. If a delete or a load of the file fails, rows
  can stay in the file beyond 50 until the next start that loads it or until
  they expire. An older
  version of the app cannot read the new rows and deletes them.
- **Transport.** `clipboard.chunk` with the structured form as the
  transferred bytes, the same chunk size, ordering, one-transfer-per-
  connection and receive budget as images and files (see Files). No field
  is added to the chunk payload: `ChunkPayload` is `deny_unknown_fields`,
  so a new field would make a peer from before PV-31 answer `malformed`.
  With the fields unchanged, such a peer answers `unsupported_mime`,
  because its decoder checks `mimeType` first, and the reply carries the
  `transferId` because chunk 0's `messageId` is the `transferId`. Either
  reply ends the link; the sender maps `unsupported_mime` to its fixed
  message.
- Auto Sync stays text-only.

### Files

- One regular file per send, read by path from `arboard` `get().file_list()`.
  A folder, several files, or a path that is not a regular file is refused
  on the sender with a fixed message.
- Size: at most 25 MiB. Measured on loopback: 3.6 MiB/s direct and
  1.5–2.1 MiB/s through the Go relay, about 13 ms per 48 KiB chunk.
  Computed from those rates (a single 25 MiB transfer was not run): at
  1.5 MiB/s, 25 MiB takes about 17 s, inside the 60 s `TRANSFER_LIMIT` with
  room for a real network; 100 MiB (the spike's proposal) would take about
  67 s and exceed `TRANSFER_LIMIT`.
- The MIME type is a label for display only, never trusted and never used to
  choose an action. Transport is `clipboard.chunk` with
  `mimeType: "application/octet-stream"` and no new payload field (see Rich
  text). The file name travels inside the transferred bytes, as a
  length-prefixed UTF-8 header of at most 255 bytes ahead of the content,
  and counts toward the 25 MiB; the exact layout is left to PV-31b. A header
  longer than 255 bytes or than the transfer, or not valid UTF-8, is
  refused with `malformed`.
- Receive memory has one budget for every chunk transfer of every type
  (images, HTML, files), across all connections: 75 MiB in total, counting
  every held item (received images, HTML waiting in the list, files) until
  it is dropped, and the buffers of transfers in progress. Each peer
  (fingerprint) may use at most one third of it and hold at most one file,
  and may have at most 2 incoming links open at once; the receiver accepts at
  most 8 incoming links in total. A transfer is charged its declared `size`
  at chunk 0 and refused with `too_large` if that would pass the budget or
  the peer's share; once charged, its buffer is reserved once with
  `try_reserve_exact(size)` (a failed reservation is `too_large`), so its
  capacity equals the charge and never doubles. The budget is what makes
  this safe; PV-25 grew the buffer by arrival because it had none. A transfer that ends or
  fails returns only the part not held: a delivered item stays charged until
  Clear, its timeout, or eviction. Eviction for memory drops the oldest image or
  rich text of the same peer only, so one peer cannot push out another
  peer's items this way; the 50-item list has its own rule (see Shared list
  and history). A file is never evicted: a transfer that does not fit beside
  it is refused (amended with the owner's approval on 2026-12-22, PV-31b;
  before, only a file with an open save dialog was safe). A transfer past the peer's share first
  evicts that peer's own oldest items when that is enough to make room;
  otherwise it evicts nothing and is refused. Clear while a save dialog is open drops
  that item when the dialog closes. Links are
  counted per fingerprint from the inner TLS session, with one counter for
  LAN and relay, never from what the relay claims. Each incoming link's TLS
  and WebSocket handshake runs in its own task, bounded by `connect_timeout`
  and the link caps, so a slow peer cannot stall the accept loop. Because the
  fingerprint is known only after TLS, pending handshakes are capped before
  TLS, with separate quotas of 8 for LAN and 8 for relay so one side cannot
  starve the other. LAN: at most 2 per full source address (`/128` for IPv6,
  after `IpAddr::to_canonical`, so `::ffff:a.b.c.d` equals `a.b.c.d`; a /64
  is not used as a key because every host on a home LAN shares one, and all
  link-local addresses share `fe80::/64`). Relay: at most 2 per claimed
  sender (`from`); a `from` that is not pinned is already dropped before any
  link exists. Deadlines run from TCP accept, not from the first byte: on
  the LAN a handshake must finish TLS and the PV-09 authentication within
  2 s; over the relay within 10 s, because the inner TLS, WebSocket and
  PV-09 take about three round trips end to end and share one session with
  a file in flight. On the pairing port the 2 s covers TLS only; the
  pairing confirmation keeps its own 60 s limit. When a quota is full, a
  new connection evicts a pending handshake chosen at random from that
  quota, not the oldest, so a flooder cannot time its evictions to remove
  the honest one every time. Remaining pre-authentication risk, accepted
  and stated plainly: a host on the same LAN that opens connections fast
  enough, or holds several addresses, can deny LAN pairing and LAN sync
  entirely; random eviction only makes that cost more connections. This is
  accepted because a host on the LAN can already deny service by flooding
  the network itself; the relay path is unaffected by it, and a hostile
  relay can only drop traffic, which it can always do. The owner accepted this risk on 2026-12-17 after the seventh review. So one hostile peer can fill only its own share,
  and only for `TRANSFER_LIMIT` (60 s) per transfer or until its held file
  is dropped. Today's image path has no connection cap; closing that is
  part of PV-31d below.
- The receiver lists name, size and sender, and drops a file on Clear, on
  exit, 10 minutes after arrival, or once it is saved; dropping returns its
  charge. A file whose save dialog is open is not dropped by the timeout; it
  is dropped when the dialog closes if it is overdue by then. Nothing is
  written to disk before Save.
- **No file is ever opened, run or previewed by Pastevia.** There is no
  "Open" button. Save is one IPC command, `save_file(id)`, which takes no
  path: Rust opens the native save dialog with the sanitized name as the
  suggestion and writes only to the path the user picks there, so a
  compromised webview cannot choose where a file goes. One save dialog is
  open at a time; a second `save_file` while one is open returns a fixed
  "busy" error instead of opening another.
- Name rule (tested in the spike, 10 cases): keep the last component after
  `/` and `\`; drop control characters and every
  `Default_Ignorable_Code_Point`;
  replace `<>:"|?*` with `_`; trim trailing dots and spaces; prefix `_` when
  the stem (the part before the first dot, trailing spaces trimmed) is a
  reserved device name (`CON PRN AUX NUL CLOCK$ CONIN$ CONOUT$ COM0–9 LPT0–9`,
  and `COM`/`LPT` followed by `¹ ² ³`), any case, so `CON .txt` and
  `con.tar.gz` are caught; cut to 200 bytes on a character boundary keeping
  the extension when it is at most 20 bytes, otherwise cutting the whole
  name; `file` when empty.
  Names Explorer acts on just by showing the folder (`desktop.ini` and the
  extensions `.url .lnk .scf .library-ms .searchConnector-ms .search-ms
  .website .theme .themepack .deskthemepack`, any case, checked after the
  trailing dots and spaces are trimmed) get `.txt` appended, the same rule
  applies to a name the user types in the dialog, and the list lives in one
  place that is updated when a Windows advisory names a new type; so viewing the save folder cannot make Explorer fetch a
  remote path.
- Every saved file gets a `Zone.Identifier` stream with `ZoneId=3`, so
  Windows treats it as downloaded from the internet when the user opens it.
  The file is created in the chosen folder under a random name ending in
  `.pastevia-partial` (an extension nothing acts on), the stream is written
  first, then the content, and only then is it renamed to the chosen name,
  so even a crash leaves only a marked, inert partial file. If the stream
  cannot be written (FAT32, exFAT, a share without streams), or any later
  step or the rename fails, the temporary file is removed, an existing file at the chosen path is left as
  it was, and the user sees a fixed error.
- Peers that do not know the type answer `unsupported_mime`; the sender
  shows "device does not support this type".

## Consequences

- PV-25's "received bytes never reach disk" holds for images and rich
  text. For files it becomes: written only on the user's Save, only to the
  path the user chose, with a `Zone.Identifier` stream.
- The sender links an HTML parser (html5ever) to convert its own clipboard;
  the receive path links none. Its binary size cost is not measured, and
  `cargo audit` joins the gates of PV-31a.
- Throughput does not set the file limit on a LAN: the 13 ms per chunk was a
  timer wait in the sender, now removed (PV-31c). Through the relay the
  relay's own rate limit sets the time, and one peer's memory share (25 MiB)
  keeps the file limit where it is.
- Received rich text is never rendered, so formatting is visible only after
  pasting elsewhere. Formatting outside the schema (colours, fonts, images,
  superscripts) is lost by design.

## Follow-up tickets

- **PV-31a — rich text on Windows (structured form).** Accepted when: a
  Chrome copy of the Wikipedia sample arrives and Copy puts the generated
  HTML and plain text on the receiver's clipboard, keeping text, bold,
  links, lists and tables; the receive path links no HTML parser (checked
  with `cargo tree` on the receiver crate); a declared size over 1 MiB is
  refused before any byte is stored; 2,001 blocks, 10,001 runs, 256 KiB + 1
  of text, a 2 KiB + 1 `href`, 64 KiB + 1 of `href` in total, an unknown
  field and a wrong `kind` are refused with `malformed`; `javascript:`,
  `http:`, `//host`, relative and userinfo links lose their link and keep
  their text; an IDN host is shown in punycode; `U+202E`, `U+200F`,
  `U+061C`, `U+200B` and `U+FEFF` are removed from text and targets while an
  emoji with ZWJ and VS16 keeps its form; text containing `<script>` and
  `&` arrives escaped in the generated HTML, and a link whose path holds `'`
  is written with it escaped; the array form of the schema
  (`{"v":1,"blocks":[["p",…]]}`) is refused; `https://0x7f.1/`,
  `https://192.168.1.1/`, `https://localhost/`, `https://localhost./`,
  `https://x.localhost/` and `https://intranet/` lose their link; a `href`
  that grows past 2 KiB when re-serialized loses its link; U+0000, other C0
  and C1 controls are removed while the Scotland flag and a text-style
  variation selector survive; tag characters outside a flag sequence and a
  second variation selector on one base are removed; cells out of order and
  a repeated table id are refused with `malformed`, and a table with a
  missing cell is written with only the cells present; a duplicate key, an
  unknown field, and `list` or `row` on the wrong `kind` are refused with
  `malformed`; a 1 MiB input of 10,000 runs
  whose links total 64 KiB generates under 1 MiB or falls back to plain
  text, in under 100 ms; raw clipboard HTML over 1 MiB is sent as plain text;
  history holds plain text only, cut to 64 KiB; a peer from before PV-31
  answers `unsupported_mime` and the sender shows the fixed message;
  `cargo audit` passes.
- **PV-31b — single-file send with Save on Windows.** Accepted when: a file
  up to 25 MiB arrives and is saved only through the save dialog; 25 MiB + 1
  byte is refused on both sides; a folder or several files are refused;
  every name in the spike's table is saved under its sanitized form; a saved
  file carries `Zone.Identifier`; nothing is written before Save; Clear, exit and the
  10-minute timeout drop the bytes; a second held file from one peer, or a
  transfer past the peer's share or the 75 MiB budget, is refused with
  `too_large` before any byte is stored; a declared `size` over 25 MiB is refused before any byte is
  stored; a peer from before PV-31 answers `unsupported_mime`; `save_file`
  takes no path and a second call while a dialog is open returns busy; the
  timeout does not drop a file whose dialog is open; a saved file returns its
  charge; `CONIN$.txt`, `COM¹.txt`, `LPT0`, `CON .txt` and a name with
  `U+200E` are saved under their sanitized form; a name header over 255
  bytes, past the transfer or not UTF-8 is refused; a 25 MiB transfer's
  buffer capacity equals its size; a peer that stalls its handshake does not
  delay another peer's link; a new connection past a full LAN or relay quota evicts a random pending handshake of that quota;
  a held file is not evicted and Clear waits for the dialog;
  `CLOCK$` and a name whose extension is over 20 bytes are sanitized; `cargo audit` passes; `desktop.ini` and the
  listed extensions are saved with
  `.txt` appended, also `report.theme.` and a name typed in the dialog; a
  failed stream write or rename leaves no file and keeps an existing one; a
  partial file is created with its stream before any content.
- **PV-31d — receive budget for all chunk transfers.** The shared budget,
  per-peer share and link caps above, applied to the existing image path
  before PV-31a or PV-31b ships. Accepted when: N parallel links from one
  peer each sending a 10 MiB image cannot hold more than the peer's share;
  received images stay charged until dropped and one peer's images never
  evict another peer's; a peer reaching the receiver over LAN and relay at
  once is counted once;
  a third link from one peer and a ninth link in total are refused; a third
  pending handshake from one LAN address, also written as `::ffff:a.b.c.d`,
  is closed while two hosts in one IPv6 /64 each get their 2; a LAN
  handshake not authenticated within 2 s of TCP accept (also one that sent
  nothing, or its ClientHello and then stalled) is closed; a relay handshake
  over a link with 300 ms round trips and a file in flight completes within
  its 10 s; a pairing confirmation that waits 30 s still succeeds; a full
  quota evicts a random pending handshake; a third pending relay handshake
  claiming one `from` is closed; a
  stalled transfer returns its charge at `TRANSFER_LIMIT`.
- **PV-31c — chunk throughput.** Find the cause of about 13 ms per chunk on
  loopback before any file limit above 25 MiB. Done on 2026-12-22: see
  `docs/verification/PV-31c.md`.

## Not measured

- macOS, Linux, Android, iOS and the browser client: no clipboard HTML or
  file measurement was run. Each platform needs its own ticket; until then
  the send commands there answer "not supported on this device".
- Edge, Word and Excel as HTML sources (Edge not driven by the agent; Word
  and Excel not installed).
- Real networks: all throughput numbers are loopback on one PC.
- The Explorer "came from another computer" notice on a saved file (the
  stream's presence was verified; the notice itself was not looked at).
