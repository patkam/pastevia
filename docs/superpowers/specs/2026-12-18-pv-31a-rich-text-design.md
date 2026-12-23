# PV-31a Structured Rich Text Design

Status: approach approved by the owner on 2026-12-18.

ADR 0003 (`docs/adr/0003-rich-text-and-files.md`, section Rich text and the
PV-31a follow-up ticket) is the authority for the wire form, every limit, the
link and character rules and the acceptance criteria. This document records
how it is built and the points the ADR left open.

## Why

Text copied from a page loses its bold, links, lists and tables when it is
sent through Pastevia. The owner wants to keep them without letting a peer's
HTML near the receiver.

## Goals

- Send the formatted clipboard from Windows and paste it formatted on another
  Windows PC.
- The receive path links no HTML parser, and this can be checked.
- The user sees the text and every link target before pressing Copy.

## Non-goals

- Files (PV-31b), throughput (PV-31c), rich text through Auto Sync.
- Sending rich text from, or writing HTML on, anything but Windows.
- Showing formatting inside Pastevia.
- Rich text to or from the browser client.

## Approaches

1. **A new crate `pastevia-rich` for the form, its checks and the generated
   HTML; the HTML parser only in the Windows sender (chosen).**
   `cargo tree -p pastevia-rich` proves the receive path has no HTML parser.
2. The same code inside `pastevia-proto`. Rejected: the browser client would
   carry the `url` crate and its tables for a feature it does not have.
3. Everything in the app crate. Rejected: the app crate also holds the
   sender's parser, so `cargo tree` could prove nothing.

## Parts

- **`pastevia-rich`** (`src-core/rich`): the types, a map-only `Deserialize`,
  `parse` (schema, limits, characters, links), `encode` for the sender, and
  `text`, `links` and `html` for the receiver. Dependencies: `serde`,
  `serde_json`, `url`.
- **Protocol**: a third MIME type with its own 1 MiB size limit, checked in
  the chunk decoder. No new payload field.
- **Sender** (`src-core/src/html.rs`, Windows only): parses the clipboard
  fragment with `dom_query` 0.30 (html5ever 0.40, both already in
  `Cargo.lock`) and walks the tree without recursion into blocks.
- **Receiver**: a rich item appears in the existing incoming list. Its
  formatting is held in memory next to the images, under the same budget.
- **UI**: a "Keep format" button next to "Image" for each device, on Windows
  only. A rich item lists its link targets, and its Copy writes HTML and
  plain text.

## Decisions on points the ADR left open

- **What is sent.** The button reads the clipboard when it is pressed. The
  text box is not used, because the user may have edited it.
- **Falling back.** No HTML on the clipboard, HTML over 1 MiB, a result that
  does not fit the limits, or a conversion longer than 5 s: the clipboard's
  plain text is sent and a notice says so. The 5 s limit exists because a
  hostile page can make an HTML parser take minutes. The abandoned conversion
  still runs to its end on its own thread.
- **Budget.** A rich transfer is charged a fixed 3 MiB, not its declared
  size. The receiver holds the 1 MiB transfer while it builds at most 1 MiB
  of HTML, 256 KiB of text and 64 KiB of links, so the declared size would
  undercount.
- **Eviction.** At most 5 rich items per peer. When a peer needs room, its
  oldest item goes first, image or rich. An evicted rich item stays in the
  list as plain text cut to 64 KiB. Deleting the item or Clear drops both.
- **Long links.** A `href` over 2 KiB as received is `malformed`. One that
  passes 2 KiB only when re-serialized loses its link and keeps its text.
- **Text limit.** The 256 KiB limit counts the text as received, before
  characters are removed.
- **Line breaks.** `<br>` is a line feed inside a run. The generated HTML
  writes it as `<br>`, except in `pre`.
- **Auto Sync.** A received rich item is never written to the clipboard by
  itself. Pressing Copy with Auto Sync on sends the plain text on, as Copy
  does today for every item.
- **Other platforms.** They receive rich items and show text and links. Copy
  writes plain text only.

## Accepted limits

- Formatting does not survive a restart; history keeps plain text.
- A peer from before PV-31 refuses the transfer. The user sees a fixed
  message and can press Send instead.
- macOS, Linux, Android and iOS behavior is not tested on those systems.
