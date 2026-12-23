# PV-31a Structured Rich Text Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Send formatted clipboard text between Windows PCs without ever
parsing a peer's HTML.

**Architecture:** A new crate, `pastevia-rich`, owns the JSON form, its checks
and the generated HTML. The Windows sender converts its own clipboard HTML
into that form and sends it through the existing chunk path. The receiver
holds the result under the PV-31d budget and shows it in the incoming list.

**Tech Stack:** Rust 2024, `serde`, `serde_json`, `url` 2, `dom_query` 0.30
(Windows sender only), `arboard`; React/TS.

**Spec:** `docs/superpowers/specs/2026-12-18-pv-31a-rich-text-design.md` and
`docs/adr/0003-rich-text-and-files.md` (section Rich text, ticket PV-31a)

## Global Constraints

- BASE: `main` after the `serde_json` 1.0.157 fix. Branch `pv-31a-rich-text`.
  No commit before phase 7; each task is recorded as `BASE..working-tree`.
- MIME type: `application/vnd.pastevia.rich+json`. Form version 1.
- Limits: 1 MiB transfer, 2,000 blocks, 10,000 runs, 256 KiB text, 2 KiB per
  `href`, 64 KiB of `href` in total, 1 MiB generated HTML, 3 MiB charge, 5
  rich items per peer, 5 s conversion, 64 KiB stored text.
- `level` 0..3, `row` 0..99, `col` 0..19, `table` 0..49.
- No comments in code (AGENTS.md). Dependencies: only those named above.
- Received HTML, text and links never appear in `Debug` output or errors.
- Coverage stays at or above 95% lines in `src-app`, `src-core` and `relay`.
- Run Rust commands from `src-core/`.

## Review Focus

- The same image and rich transfers mixed from one peer: the oldest goes
  first and every charge comes back (Task 5).
- A rich item deleted or cleared while Copy runs: an error or the old
  content, never a leak or a panic (Task 5).
- Clipboard HTML nested 100,000 levels deep: no stack overflow in the walk or
  in dropping the tree (Task 4).
- A run that is only removed characters, and a document that is empty after
  cleaning: refused or shown empty, never a panic (Task 2).
- A link whose visible text looks like another address: the real target is in
  the list before Copy (Task 7).

---

### Task 1: The form and its parser

**Files:**

- Create: `src-core/rich/Cargo.toml`, `src-core/rich/src/lib.rs`
- Modify: `src-core/Cargo.toml` (members, default-members, dependency)

**Interfaces:**

```text
pub const MAX_BYTES: usize = 1024 * 1024;
pub enum List { Ul, Ol }
pub enum Kind { P, H(u8), Quote, Pre, Li { list: List, level: u8 },
                Cell { table: u8, row: u8, col: u8 } }
pub struct Run { pub text: String, pub b: bool, pub i: bool, pub u: bool,
                 pub s: bool, pub code: bool, pub href: Option<String> }
pub struct Block { pub kind: Kind, pub runs: Vec<Run> }
pub struct Doc { .. }                  (blocks private, Debug prints counts)
pub struct Malformed;
pub fn parse(bytes: &[u8]) -> Result<Doc, Malformed>
```

- [ ] **Step 1: Write the failing tests** in `rich/src/lib.rs`:
  - `accepts_every_kind`: one document with each kind parses.
  - `refuses_wrong_shapes`, a table of inputs that all return `Malformed`:
    the array form `{"v":1,"blocks":[["p",[]]]}`, `[1,[]]`, a run as an
    array, `"v":2`, a missing `v`, an unknown field at each level, a
    duplicate key at each level, `"kind":"h7"`, `"kind":{"p":null}`, `list`
    or `level` on `p`, `row` on `li`, `li` without `list` or `level`, `cell`
    without `row`, `col` or `table`, `level` 4, `row` 100, `col` 20, `table`
    50, `1.0` for `row`, trailing bytes, invalid UTF-8.
  - `refuses_past_each_limit`: 2,000 blocks, 10,000 runs, 262,144 bytes of
    text, a 2,048-byte `href` and 65,536 bytes of `href` in total pass; one
    more of each is `Malformed`. 1,048,577 bytes is `Malformed`.
  - `refuses_tables_out_of_order`: cells `(0,1),(0,0)`, a repeated
    `(row,col)`, a table id that returns after another block or table, and
    ids that decrease are `Malformed`; `(0,0),(1,1)` passes.
- [ ] **Step 2: Run** `cargo test -p pastevia-rich`. Expected: compile error,
      `parse` missing.
- [ ] **Step 3: Implement** `parse`. `Doc`, `Block` and `Run` each get a
      `Visitor` with only `visit_map`, called through `deserialize_map`.
      `kind` and `list` are read as strings and matched. Booleans may be
      `false`. Limits are checked after parsing, on the values as received.
- [ ] **Step 4: Run** `cargo test -p pastevia-rich`. Expected: PASS.

### Task 2: Characters and links

**Files:**

- Create: `src-core/rich/src/clean.rs`
- Modify: `src-core/rich/src/lib.rs` (`parse` cleans every run)

**Interfaces:**

```text
pub(crate) fn text(s: &str) -> String
pub(crate) fn link(s: &str) -> Option<String>
```

- [ ] **Step 1: Write the failing tests** in `clean.rs`:
  - `removes_hidden_and_control_characters`: each character and each end of
    each range in the ADR list is removed; tab, LF, CR and U+200D stay.
  - `keeps_emoji_flags_and_one_selector`: the ZWJ family emoji, a heart with
    VS16, a text-style `U+2764 U+FE0E` and the Scotland flag are unchanged.
  - `removes_stray_tags_and_extra_selectors`: tag characters without U+1F3F4,
    a sequence without U+E007F, one with 8 tag letters, a second selector on
    one base and a selector at the start are removed.
  - `keeps_only_public_https_links`: `https://example.com/a'b` is kept;
    `javascript:alert(1)`, `http://example.com`, `//example.com`, `/a`,
    `https://u:p@example.com`, `https://0x7f.1/`, `https://192.168.1.1/`,
    `https://[::1]/`, `https://localhost/`, `https://localhost./`,
    `https://x.localhost/` and `https://intranet/` are `None`.
  - `shows_idn_hosts_in_punycode`: `https://ไทย.com/` starts with
    `https://xn--`.
  - `drops_a_link_that_grows_past_2_kib`: 600 Thai letters in the path (1,800
    bytes as received, 5,400 re-serialized).
  - `cleans_targets`: U+202E, U+200F, U+061C, U+200B and U+FEFF inside a
    target are gone.
  - In `lib.rs`, `cleaned_empty_document_is_accepted`: a run of only U+200B
    gives empty text and no panic.
- [ ] **Step 2: Run** `cargo test -p pastevia-rich`. Expected: FAIL.
- [ ] **Step 3: Implement** both functions with explicit ranges. The
      `Default_Ignorable_Code_Point` ranges are a constant table copied from
      Unicode's `DerivedCoreProperties.txt`; the verification document names
      the version. Total `href` size is checked again after re-serializing.
- [ ] **Step 4: Run** `cargo test -p pastevia-rich`. Expected: PASS.

### Task 3: Output and encoding

**Files:**

- Create: `src-core/rich/src/output.rs`
- Modify: `src-core/rich/src/lib.rs`

**Interfaces:**

```text
impl Doc {
    pub fn text(&self) -> String
    pub fn links(&self) -> Vec<String>       (distinct, in order)
    pub fn html(&self) -> Option<String>     (None past 1 MiB)
}
pub fn encode(blocks: Vec<Block>) -> Option<Vec<u8>>
```

- [ ] **Step 1: Write the failing tests**:
  - `html_uses_fixed_tags`: exact output for every kind and flag, a nested
    list (`ul` level 0, `ol` level 1, back to 0) and a link.
  - `html_escapes_text_and_links`: `<script>&"'` in text, and `'` in a path,
    come out as entities.
  - `missing_cells_are_not_filled_in`: cells `(0,0),(1,1)` give two rows of
    one cell each.
  - `line_feeds_become_br_outside_pre`.
  - `text_joins_runs_and_separates_blocks`.
  - `generation_stops_past_1_mib`: 256 KiB of `'` in 1,000 runs is `None`.
  - `encode_round_trips` through `parse`, and `encode_refuses_past_limits`
    (2,001 blocks give `None`).
  - `worst_case_is_fast` (`#[ignore]`, release only): 10,000 runs with 64 KiB
    of links, near 1 MiB of JSON; `parse` plus `html` under 100 ms.
- [ ] **Step 2: Run** `cargo test -p pastevia-rich`. Expected: FAIL.
- [ ] **Step 3: Implement.** Generation checks the length after every run and
      uses loops only. `encode` cleans runs, writes JSON without false flags,
      and returns `None` unless `parse` accepts the result.
- [ ] **Step 4: Run** `cargo test -p pastevia-rich`, then
      `cargo test -p pastevia-rich --release -- --ignored`. Expected: PASS;
      record the time.
- [ ] **Step 5: Run** `cargo tree -p pastevia-rich -e normal`. Expected: no
      `html5ever`, `markup5ever`, `dom_query`, `scraper` or `ammonia`.

### Task 4: The Windows sender's conversion

**Files:**

- Create: `src-core/src/html.rs`
- Modify: `src-core/Cargo.toml` (`dom_query` under `cfg(windows)`),
  `src-core/src/lib.rs`, `src-core/src/clipboard.rs`,
  `src-core/src/clipboard/system.rs`

**Interfaces:**

```text
pub const MAX_HTML: usize = 1024 * 1024;
pub fn convert(html: &str) -> Option<Vec<u8>>            (html.rs)
trait Clipboard {
    fn read_html(&mut self) -> Result<String, ClipboardError>   (default NotSupported)
    fn write_html(&mut self, html: &str, text: &str)
        -> Result<(), ClipboardError>                           (default NotSupported)
}
```

- [ ] **Step 1: Write the failing tests** in `html.rs`:
  - `keeps_bold_links_lists_and_tables`: a Chrome-style fragment with inline
    `style` attributes, parsed back with `pastevia_rich::parse`.
  - `drops_active_and_hidden_content`: `script`, `style`, `title`, `template`
    and `img` leave nothing; `onclick` and a `javascript:` link leave text.
  - `collapses_white_space_outside_pre` and `br_is_a_line_feed`.
  - `bold_from_style_counts`: `font-weight:700` is bold, and Google Docs'
    wrapping `<b style="font-weight:normal">` is not.
  - `nested_tables_become_paragraphs`, `deep_lists_stop_at_level_3`,
    `tables_past_the_limits_give_none`.
  - `deep_nesting_does_not_overflow`: 100,000 nested `div`.
  - `refuses_html_over_1_mib`, `empty_html_gives_none`.
  - In `clipboard.rs`, `memory_clipboard_round_trips_html`.
- [ ] **Step 2: Run** `cargo test --lib html`. Expected: compile error.
- [ ] **Step 3: Implement** `convert` with `dom_query::Document::fragment` and
      a walk over `first_child`, `next_sibling` and `parent`. `read_html`
      uses `get().html()` and maps every error but `Unavailable("occupied")`
      to `Empty`. `write_html` uses `exclude_from_cloud()` and
      `set().html(html, Some(text))`.
- [ ] **Step 4: Run** `cargo test --lib html`. Expected: PASS.

### Task 5: Protocol, receiver and store

**Files:**

- Modify: `src-core/proto/src/mime.rs`, `src-core/proto/src/protocol.rs`,
  `src-core/src/picture.rs`, `src-core/src/protocol.rs`,
  `src-core/src/transport.rs`, `src-core/src/sync.rs`

**Interfaces:**

```text
Mime::Rich;  impl Mime { pub fn max_bytes(self) -> usize }
pub fn chunks(own_id, first_sequence, transfer_id, mime: Mime, bytes: &[u8])
    -> Vec<Envelope>
pub const RICH_CHARGE: u64 = 3 * 1024 * 1024;
Delivery::Rich { id: Uuid, doc: Doc, charge: Charge }
pub struct Rich { text: String, links: Vec<String>, html: Option<String>, .. }
pub struct Item { id, from, text, fav, links: Option<Vec<String>> }
impl Inbox { pub fn rich(&self, id: u64) -> Result<Arc<Rich>, &'static str> }
```

- [ ] **Step 1: Write the failing tests**:
  - Protocol: `rich_size_over_1_mib_is_too_large` (1,048,577 refused at chunk
    0, 1,048,576 accepted); the image limit stays 10 MiB.
  - `picture.rs`: `rich_mime_is_not_a_picture` gives `UnsupportedMime`.
  - Receiver: `rich_transfer_is_delivered_and_acked`,
    `bad_rich_transfer_is_malformed_and_returns_its_charge`,
    `rich_transfer_charges_3_mib`.
  - Store: `rich_item_lists_text_and_links`,
    `sixth_rich_item_turns_the_oldest_into_plain_text`,
    `oldest_item_goes_first_across_images_and_rich`,
    `removing_or_clearing_returns_the_charge`,
    `evicted_item_keeps_64_kib_on_a_character_boundary`,
    `history_gets_plain_text_cut_to_64_kib`,
    `rich_item_is_not_written_by_auto_sync`,
    `resent_rich_item_is_acknowledged_once`.
- [ ] **Step 2: Run** `cargo test --workspace`. Expected: compile errors, then
      FAIL.
- [ ] **Step 3: Implement.** The inbox item owns `Arc<Mutex<Option<Arc<Rich>>>>`
      and the charge lives in `Rich`. The store that holds images keeps a
      `Weak` to that slot in the same per-peer order, so eviction empties the
      slot, and dropping the item returns the charge. Dead `Weak` entries are
      removed on every `reserve`. A document whose HTML passes 1 MiB is held
      with `html: None`.
- [ ] **Step 4: Run** `cargo test --workspace`. Expected: PASS.

### Task 6: Sending and IPC

**Files:**

- Modify: `src-core/src/sync.rs`, `src-core/src/commands.rs`,
  `src-core/src/lib.rs`, `src-core/build.rs`,
  `src-core/capabilities/default.json`, `src-core/permissions/autogenerated`

**Interfaces:**

```text
pub enum Outgoing { Rich(Vec<u8>), Plain(String) }
pub fn read_outgoing(cb: &mut impl Clipboard, limit: Duration)
    -> Result<Outgoing, String>
send_rich(id: String) -> Result<bool, String>      (true when formatted)
copy_incoming(id: u64) -> Result<(), String>
```

Error labels: `formatted text is not sent to a web browser`,
`device does not support formatted text` (`unsupported_mime`,
`unsupported_type`), `device has no room for the text` (`too_large`),
`formatted text refused` (`malformed`). The last three join `FINAL`.

- [ ] **Step 1: Write the failing tests**:
  - `rich_rejections_map_to_fixed_labels`.
  - `old_peer_answers_unsupported_mime`: a receiver stub that replies as the
    decoder did before this change; the sender returns the fixed label once
    and does not retry.
  - `outgoing_falls_back_to_plain_text`: no HTML, HTML over 1 MiB, and a
    conversion past the limit (injected slow converter).
  - `web_peers_get_no_rich_text`.
  - `rich_text_crosses_lan_and_relay`: two nodes; the item lists its links.
  - `copy_writes_html_and_text`, `copy_without_html_support_writes_text`,
    `copy_of_a_plain_item_writes_text`, `copy_of_a_missing_item_is_an_error`.
  - The existing capability test lists both new commands.
- [ ] **Step 2: Run** `cargo test --lib`. Expected: FAIL.
- [ ] **Step 3: Implement.** `send_image_once`, `send_image_to` and
      `send_image_relay` take `mime`, bytes and a label function instead of a
      `Picture`, so both kinds share one path. Reading and converting run in
      `spawn_blocking`. `send_rich` refuses on other systems through
      `read_html`'s default.
- [ ] **Step 4: Run** `cargo test --lib`. Expected: PASS.

### Task 7: UI

**Files:**

- Modify: `src-app/App.tsx`, `src-app/Pairing.tsx`, `src-app/Incoming.tsx`,
  `src-app/platform.ts`, `src-app/vite-env.d.ts`, `src-app/i18n.ts`,
  `vite.config.ts` and their tests

**Interfaces:** `richTextFor(platform: string | undefined): boolean`, exposed
as `__RICH_TEXT__` in the way `__WEB_PAIRING__` is. `list_incoming` items gain
`links: string[] | null`.

Copy text: button `คงรูปแบบ` / `Keep format`; notice
`ส่งเป็นข้อความล้วน เพราะคงรูปแบบไม่ได้` /
`Sent as plain text because the format could not be kept`; heading
`ลิงก์ N รายการ` / `N links`.

- [ ] **Step 1: Write the failing tests**:
  - The button calls `send_rich`, is disabled for web peers and while sending,
    and is absent when `__RICH_TEXT__` is false.
  - `false` from `send_rich` shows the notice; each new error label has text
    in both languages.
  - A rich item shows every target as text, not as a link element, and Copy
    calls `copy_incoming`; a plain item still calls `write_clipboard`.
- [ ] **Step 2: Run** `pnpm test`. Expected: FAIL.
- [ ] **Step 3: Implement.** Targets sit in a list with a fixed height that
      scrolls and is never collapsed.
- [ ] **Step 4: Run** `pnpm test`. Expected: PASS, lines at or above 95%.

### Task 8: Real clipboard, documents and gates

**Files:**

- Create: `docs/verification/PV-31a.md`
- Modify: `AGENTS.md` (add `cargo audit` to the commands)

- [ ] **Step 1:** Add `#[ignore]` test `clipboard_round_trip` that reads the
      real clipboard, converts it, sends it over loopback and writes the
      result back. Copy the Wikipedia sample from Chrome, run it, paste into a
      `contenteditable` page in Chrome, and record text, bold, link, list and
      table counts. This step replaces the owner's clipboard: ask first.
- [ ] **Step 2:** Run every command in `AGENTS.md`, `through_go_relay`,
      `cargo audit` and the `cargo tree` check. Record each result.
- [ ] **Step 3:** Map every ADR criterion to its test in
      `docs/verification/PV-31a.md`, list what was not tested, then format the
      documents and run `pnpm lint`.
