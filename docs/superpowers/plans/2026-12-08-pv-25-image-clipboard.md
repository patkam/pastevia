# PV-25 Image Clipboard & Chunking Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Send a PNG or JPEG clipboard image between Windows and Android in
`clipboard.chunk` messages, preview it on the receiver, and copy it to the
receiver's clipboard, keeping received images in memory only.

**Architecture:** A `picture` module validates images (type, size, pixels from
the header). `protocol` gains `Body::ClipboardChunk`; `transport::receive`
reassembles one transfer per connection and delivers a `Delivery` enum;
`sync` gains an image sender and an in-memory `Images` store. The `Clipboard`
trait gains image methods (Windows via `arboard`, Android via new plugin
commands and an in-memory `ContentProvider`). Five Tauri commands feed a send
button and an image list in the UI.

**Tech Stack:** Rust (Tauri 2, tokio, tungstenite, `image`, `base64`,
`arboard` `image-data`), Kotlin (Android plugin), React/TS, Vitest, Biome.

**Spec:** `docs/superpowers/specs/2026-12-08-pv-25-image-clipboard-design.md`

## Global Constraints

- No comments in code or config, doc comments included (AGENTS.md).
- Wire MIME allow-list: `image/png`, `image/jpeg`. Anything else: `unsupported_mime`.
- `MAX_IMAGE_BYTES = 10 * 1024 * 1024`; `MAX_PIXELS = 40_000_000`; `CHUNK_BYTES = 48 * 1024`; `IMAGE_CAP = 5`; `IMAGE_SEND_LIMIT = 60 s`.
- `MAX_FRAME` and `VERSION` do not change.
- The first chunk's envelope `messageId` equals `transferId`.
- Any error during a transfer: reply `reject` with `message_id = transferId`, then close the link.
- Received images never touch disk, `History`, `AutoSync` or the text writer.
- No image bytes in `Debug`, logs or error strings.
- Error labels (exact): `image exceeds 10 MiB`, `unsupported image`, `device does not support images`, `images not supported on this device`, `clipboard has no image`, `item not found`.
- macOS, Linux and iOS: image read/write returns `images not supported on this device`.
- Coverage ≥ 95% for `pnpm test` and `cargo cov`.
- No commits before phase 7 (/dev). Record tasks with `.claude/skills/dev/scripts/task-done-checked`.

## Review Focus

- An image of exactly `MAX_IMAGE_BYTES` is accepted; one byte more is refused. Test in Task 1.
- An image whose size is an exact multiple of `CHUNK_BYTES` (last chunk full, not empty). Test in Task 2.
- A 1-byte-short or 1-byte-long final chunk is `malformed`, not silently trimmed. Test in Task 2.
- An image arriving while Auto Sync is on never reaches the clipboard writer. Test in Task 5.
- Copy or preview of an image the cap already dropped gives `item not found`. Test in Task 5.

---

### Task 1: Image check (`picture` module)

**Files:**

- Create: `src-core/src/picture.rs`
- Modify: `src-core/src/lib.rs` (`mod picture;`), `src-core/Cargo.toml`

**Interfaces:**

- Produces:
  - `pub const MAX_IMAGE_BYTES: usize`, `pub const MAX_PIXELS: u64`
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)] pub enum Mime { Png, Jpeg }` with `pub fn parse(s: &str) -> Option<Mime>` and `pub fn as_str(self) -> &'static str` (`"image/png"`, `"image/jpeg"`); serializes as the MIME string.
  - `#[derive(Clone, PartialEq, Eq)] pub struct Picture { pub mime: Mime, pub bytes: Vec<u8>, pub width: u32, pub height: u32 }`; manual `Debug` printing `mime`, `len`, `width`, `height` only.
  - `pub fn Picture::check(mime: &str, bytes: Vec<u8>) -> Result<Picture, Reason>` — order: mime allow-list (`UnsupportedMime`), empty or over `MAX_IMAGE_BYTES` (`TooLarge` for over, `Malformed` for empty), magic bytes match mime (`UnsupportedMime`), header dimensions via `image::ImageReader::with_format(Cursor, fmt).into_dimensions()` (`Malformed` on error), `w as u64 * h as u64 > MAX_PIXELS` (`TooLarge`).
  - `pub fn Picture::rgba(&self) -> Result<(u32, u32, Vec<u8>), Reason>` (full decode to RGBA8; used by desktop write).
  - `pub fn Picture::from_rgba(width: u32, height: u32, rgba: &[u8]) -> Result<Picture, Reason>` (PNG encode then `check`; used by desktop read).
- Cargo: `image = { version = "0.25", default-features = false, features = ["png", "jpeg"] }`; `base64` at a version already in `Cargo.lock` whose API has `engine::general_purpose::STANDARD` (used from Task 2).

- [ ] **Step 1: Write the failing tests** in `picture.rs`, building fixtures in-test with `image` (`RgbaImage::new(w, h)` encoded to PNG/JPEG):
  - `accepts_png_and_jpeg`: width/height/mime match.
  - `rejects_unknown_mime`: `"image/webp"` → `UnsupportedMime`.
  - `rejects_magic_mismatch`: PNG bytes as `"image/jpeg"` → `UnsupportedMime`.
  - `rejects_empty`: `Malformed`.
  - `size_limit_is_inclusive`: a valid PNG padded with trailing bytes to exactly `MAX_IMAGE_BYTES` is accepted; to `MAX_IMAGE_BYTES + 1` → `TooLarge`.
  - `rejects_pixel_bomb_from_header`: a hand-built PNG with IHDR 8000×6000 and no IDAT → `TooLarge` (proves no full decode).
  - `garbage_after_magic_is_malformed`.
  - `rgba_round_trip`: `from_rgba(2, 1, ..)` then `rgba()` returns the same pixels.
  - `debug_hides_bytes`.
- [ ] **Step 2: Run** `cargo test --lib picture` in `src-core`. Expected: compile failure.
- [ ] **Step 3: Implement** the interfaces above.
- [ ] **Step 4: Run** `cargo test --lib picture`. Expected: all pass.
- [ ] **Step 5: Record** `task-done-checked <plan> 1 <BASE> -- cargo test --lib picture` (cwd `src-core`).

### Task 2: `clipboard.chunk` on the wire

**Files:**

- Modify: `src-core/src/protocol.rs`

**Interfaces:**

- Consumes: `Mime`, `Picture`, `MAX_IMAGE_BYTES` (Task 1).
- Produces:
  - `pub const CHUNK_BYTES: usize = 48 * 1024`
  - `Body::ClipboardChunk { transfer_id: Uuid, index: u32, count: u32, mime: Mime, size: u64, data: Vec<u8> }`; `Debug` prints all but `data`, which prints as its length.
  - `pub fn chunks(own_id: &str, first_sequence: u64, transfer_id: Uuid, picture: &Picture) -> Vec<Envelope>` — envelope 0 has `message_id = transfer_id`, the rest `Uuid::new_v4()`, sequences increase from `first_sequence`.
- Wire payload (camelCase, `deny_unknown_fields`): `transferId`, `index`, `count`, `mimeType`, `size`, `data` (base64 STANDARD, padded).
- `clipboard.chunk` moves from `RESERVED` to `KNOWN`.

- [ ] **Step 1: Write the failing tests**:
  - `chunk_round_trips` and `chunks_cover_the_picture`: for sizes `1`, `CHUNK_BYTES`, `CHUNK_BYTES + 1`, `3 * CHUNK_BYTES`, the decoded `data` concatenates to the picture bytes, `count == size.div_ceil(CHUNK_BYTES)`, envelope 0's `message_id == transfer_id`.
  - `chunk_frame_fits`: an encoded full chunk is `<= MAX_FRAME`.
  - `chunk_rejections` (decode of a hand-edited frame): `mimeType` `image/gif` → `UnsupportedMime`; `size` `MAX_IMAGE_BYTES + 1` → `TooLarge`; `size 0`, wrong `count`, `index == count`, non-last chunk shorter than `CHUNK_BYTES`, last chunk one byte short, last chunk one byte long, invalid base64 → `Malformed`; each with `message_id` taken from the frame.
  - `chunk_debug_hides_data`.
  - Update `round_trips_every_type` and the reserved-type test (`clipboard.chunk` no longer `UnsupportedType`).
- [ ] **Step 2: Run** `cargo test --lib protocol`. Expected: compile failure.
- [ ] **Step 3: Implement** `body_of("clipboard.chunk")` with the Task 1 constants; `encode` arm; `chunks`.
- [ ] **Step 4: Run** `cargo test --lib protocol`. Expected: all pass.
- [ ] **Step 5: Record** task 2 with `cargo test --lib protocol`.

### Task 3: Reassembly on the receiver

**Files:**

- Modify: `src-core/src/transport.rs`, `src-core/src/sync.rs` (adapt `serve` to the new channel type; behaviour unchanged for text)

**Interfaces:**

- Consumes: `Body::ClipboardChunk`, `Picture::check` (Tasks 1–2).
- Produces:
  - `pub enum Delivery { Text { id: Uuid, text: String }, Image { id: Uuid, picture: Picture } }` (manual `Debug`, no content).
  - `run_receiver(link, own_id, cfg, delivered: mpsc::Sender<Delivery>) -> TransportError`.
  - private `struct Assembly { transfer_id, count, mime, size, next: u32, buf: Vec<u8> }` with `fn start(..) -> Result<Assembly, Reason>` (index must be 0; `Vec::with_capacity(size)` only here, after decode validated `size`) and `fn push(&mut self, ..) -> Result<Option<Picture>, Reason>` (same `transfer_id`/`count`/`mime`/`size`, `index == next`; on the last chunk returns `Picture::check(mime, buf)`).
- `receive` loop: chunk with no open assembly → `start`; with one open → `push`; index 0 while open → `Malformed`. On `Err(reason)`: send `reject { message_id: Some(transfer_id), reason }`, return `Err(TransportError::Rejected(reason))`. On `Some(picture)`: deliver `Delivery::Image { id: transfer_id, .. }`, then send `ack(transfer_id)`. Chunks before the last get no reply.

- [ ] **Step 1: Write the failing tests** (in-memory `Link` pairs already used in `transport.rs` tests):
  - `assembles_multi_chunk_picture`: a 3-chunk PNG arrives as one `Delivery::Image` with equal bytes, one `ack` for the `transferId`, no reply before the last chunk.
  - `single_chunk_picture`.
  - `out_of_order_chunk_rejects_and_closes`, `changed_transfer_id_rejects`, `second_index_zero_rejects`: each yields `reject(Malformed)` with `message_id == transferId` and `run_receiver` returns `Rejected(Malformed)`; nothing delivered.
  - `invalid_assembled_image_rejects`: valid chunks whose bytes are not a PNG → `reject(UnsupportedMime)`.
  - `stalled_transfer_times_out` (tokio paused time): only chunk 0 sent; receiver returns `Timeout`, nothing delivered.
  - Existing text receive tests compile against `Delivery::Text` and still pass.
- [ ] **Step 2: Run** `cargo test --lib transport`. Expected: compile failure.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --lib`. Expected: all pass.
- [ ] **Step 5: Record** task 3 with `cargo test --lib`.

### Task 4: Image sender

**Files:**

- Modify: `src-core/src/sync.rs`, `src-core/src/commands.rs` (`IMAGE_SEND_LIMIT`)

**Interfaces:**

- Consumes: `chunks` (Task 2), receiver (Task 3).
- Produces:
  - `pub const IMAGE_SEND_LIMIT: Duration = Duration::from_secs(60)` in `commands.rs`.
  - `pub async fn send_image_once<L: Link>(link: &mut L, own_id: &str, picture: &Picture, cfg: &Config) -> Result<(), SendError>` — `greet`, send each chunk; on a send error or after the last chunk, one `recv` within `cfg.reply_timeout`: `Ack{transferId}` → `Ok`; `Reject{Some(transferId), reason}` → `Rejected(reason)`; otherwise the send or recv error.
  - `pub async fn send_image_to(addr, expected: Fingerprint, own_id, tls, picture: &Picture, cfg) -> Result<(), &'static str>` (mirrors `send_to`).
  - `pub fn image_label(e: SendError) -> &'static str`: maps `TooLarge` → `image exceeds 10 MiB`, `UnsupportedMime | Malformed` → `unsupported image`, `UnsupportedType` → `device does not support images`, the rest → `label(e)`.

- [ ] **Step 1: Write the failing tests** (loopback TLS, as `net_tests`):
  - `sends_image_to_receiver`: a 2-chunk PNG lands in the receiver's delivery channel; `Ok(())`.
  - `old_peer_reports_unsupported`: a receiver whose `decode` treats `clipboard.chunk` as reserved (test-only `Link` wrapper replying `reject(UnsupportedType)` with the frame's `messageId`, then closing) → `device does not support images`.
  - `receiver_rejection_maps_label`: receiver rejects the assembled bytes → `unsupported image`.
  - `text_after_image_still_works`: `send_image_to` then `send_to` to the same receiver both succeed.
  - `image_labels`: each mapping above.
- [ ] **Step 2: Run** `cargo test --lib sync`. Expected: compile failure.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --lib sync`. Expected: all pass.
- [ ] **Step 5: Record** task 4 with `cargo test --lib sync`.

### Task 5: In-memory `Images` store and routing

**Files:**

- Modify: `src-core/src/sync.rs`, `src-core/src/lib.rs` (state + `clear_incoming` also clears images)

**Interfaces:**

- Produces:
  - `pub const IMAGE_CAP: usize = 5`
  - `#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)] pub struct ImageInfo { pub id: u64, pub from: String, pub mime: Mime, pub size: u64, pub width: u32, pub height: u32 }`
  - `pub struct Images` with `new(cap)`, `push(&self, from: String, picture: Picture)`, `list(&self) -> Vec<ImageInfo>` (newest first), `get(&self, id: u64) -> Result<Picture, &'static str>` (`NO_ITEM`), `remove(&self, id: u64) -> Result<(), &'static str>`, `clear(&self)`.
  - `Sink::new(inbox, images: Arc<Images>, autosync, write)`; `Sink::accept(&self, from_name, from_id, delivery: Delivery)` — text path unchanged; image path dedupes by id and pushes to `Images` only.

- [ ] **Step 1: Write the failing tests**:
  - `images_cap_drops_oldest`, `images_clear`, `images_remove_and_get_unknown` (`item not found`).
  - `image_never_reaches_writer_or_autosync`: `recording(true)` sink accepts an image; writes list stays empty, `AutoSync` sees nothing, `Inbox` unchanged.
  - `duplicate_image_id_ignored`.
  - `dropped_by_cap_gives_item_not_found`: push `IMAGE_CAP + 1`, `get(first_id)` → `item not found`.
- [ ] **Step 2: Run** `cargo test --lib sync`. Expected: compile failure.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --lib`. Expected: all pass.
- [ ] **Step 5: Record** task 5 with `cargo test --lib`.

### Task 6: Clipboard image adapters (Rust side)

**Files:**

- Modify: `src-core/src/clipboard.rs`, `src-core/src/clipboard/system.rs`, `src-core/src/clipboard/mobile.rs`, `src-core/Cargo.toml` (`arboard` features `image-data` in both desktop dependency blocks)

**Interfaces:**

- Produces on `trait Clipboard`:
  - `fn read_image(&mut self) -> Result<Picture, ClipboardError>`
  - `fn write_image(&mut self, picture: &Picture) -> Result<(), ClipboardError>`
- `ClipboardError` gains `NoImage` (Display `clipboard has no image`), `NotSupported` (Display `images not supported on this device`), `BadImage(Reason)` (Display `image exceeds 10 MiB` for `TooLarge`, else `unsupported image`).
- `pub fn image_reply(reply: serde_json::Value) -> Result<Picture, ClipboardError>` parses `{ "mime": "...", "data": "<base64>" }`; missing/null `data` → `NoImage`; then `Picture::check`.
- Windows `SystemClipboard`: read `get_image()` → `Picture::from_rgba`; `ContentNotAvailable` → `NoImage`. Write `picture.rgba()` → `set().exclude_from_cloud().image(ImageData)`.
- macOS/Linux `SystemClipboard`: both → `NotSupported`.
- `MobileClipboard`: Android → plugin `readImage` / `writeImage` (`{ mime, data }`); iOS → `NotSupported`.
- `MemoryClipboard` stores an `Option<Picture>`.

- [ ] **Step 1: Write the failing tests**: `memory_clipboard_image_round_trip`, `memory_clipboard_no_image`, `image_reply_parses_and_checks` (valid PNG; null data → `NoImage`; bad base64 → `BadImage(Malformed)`; webp → `BadImage(UnsupportedMime)`), `image_errors_display_fixed_text`; `#[ignore]` `system_clipboard_image_round_trip` (Windows only, restores the previous text).
- [ ] **Step 2: Run** `cargo test --lib clipboard`. Expected: compile failure.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --lib clipboard`, then `cargo test --lib clipboard -- --ignored system_clipboard_image_round_trip`. Expected: pass; the ignored one passes on Windows.
- [ ] **Step 5: Record** task 6 with `cargo test --lib clipboard`.

### Task 7: Tauri commands and permissions

**Files:**

- Modify: `src-core/src/lib.rs`, `src-core/src/commands.rs`, `src-core/build.rs`, `src-core/capabilities/default.json`
- Create (generated by the build): `src-core/permissions/autogenerated/{send_image,list_images,image_preview,copy_image,remove_image}.toml`

**Interfaces:**

- Consumes: Tasks 4–6.
- Produces (commands):
  - `send_image(id: String) -> Result<(), String>`: read the clipboard image (desktop: `SystemClipboard`, mobile: `MobileClipboard`), then `send_first(&addrs, IMAGE_SEND_LIMIT, |a| send_image_to(..))`, `last_good.set`.
  - `list_images() -> Vec<ImageInfo>`
  - `image_preview(id: u64) -> Result<String, String>`: `data:<mime>;base64,<data>`.
  - `copy_image(id: u64) -> Result<(), String>`
  - `remove_image(id: u64) -> Result<(), String>`
- Testable helpers in `commands.rs`: `pub fn read_image_from(cb: &mut impl Clipboard) -> Result<Picture, String>`, `pub fn write_image_to(cb: &mut impl Clipboard, images: &Images, id: u64) -> Result<(), String>`, `pub fn preview_of(images: &Images, id: u64) -> Result<String, String>`.

- [ ] **Step 1: Write the failing tests** in `commands.rs`: `read_image_from` maps `NoImage`/`NotSupported` to their labels; `write_image_to` writes the stored picture and returns `item not found` for an unknown id; `preview_of` gives the exact `data:image/png;base64,` prefix and round-trips the bytes.
- [ ] **Step 2: Run** `cargo test --lib commands`. Expected: compile failure.
- [ ] **Step 3: Implement**; add the five names to `build.rs` and `allow-*` entries to `capabilities/default.json`.
- [ ] **Step 4: Run** `cargo test --lib`, then `cargo clippy --all-targets -- -D warnings`. Expected: pass; the five `.toml` files exist.
- [ ] **Step 5: Record** task 7 with `cargo test --lib`.

### Task 8: Android plugin commands

**Files:**

- Create: `src-core/gen/android/app/src/main/java/com/pastevia/app/ClipboardImage.kt`, `.../ImageProvider.kt`, `src-core/gen/android/app/src/androidTest/java/com/pastevia/app/ClipboardImageTest.kt`
- Modify: `.../PasteviaPlugin.kt` (`readImage`, `writeImage`), `src-core/gen/android/app/src/main/AndroidManifest.xml` (provider)

**Interfaces:**

- `readImage` → `{ mime, data }` from the first clip item with a `content://` URI whose `ContentResolver.getType` is `image/png` or `image/jpeg`; reads at most `10 * 1024 * 1024 + 1` bytes; no such item → `{ data: null }`; errors → reject `"unavailable"`.
- `writeImage({ mime, data })` → stores bytes in `ImageProvider` (single slot, in memory), puts `ClipData.newUri(resolver, "Pastevia", uri)` on the clipboard. Provider authority `${applicationId}.image`, `exported=false`, `grantUriPermissions=true`, serves via `openFile` with a pipe; `getType` returns the stored mime. No file written.

- [ ] **Step 1: Write the failing instrumented tests**: `writeThenReadRoundTrips` (PNG bytes), `readReturnsNullForText`, `oversizedReadIsCut` (provider holding `10 MiB + 2` bytes returns `10 MiB + 1` so Rust refuses it).
- [ ] **Step 2: Run** `./gradlew connectedDebugAndroidTest --tests com.pastevia.app.ClipboardImageTest` with the AVD running. Expected: fail.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same command. Expected: pass. Record the real output in the verification doc (Task 10).
- [ ] **Step 5: Record** task 8 with the gradle command.

### Task 9: UI — send button and image list

**Files:**

- Modify: `src-app/App.tsx`, `src-app/Incoming.tsx`, `src-app/i18n.ts`, `src-app/App.test.tsx`, `src-app/i18n.test.ts`

**Interfaces:**

- Consumes: Task 7 commands.
- Each device row gets a "send clipboard image" button calling `invoke("send_image", { id })`; status `sending` / `sent` / mapped error, the same flow as `send`.
- `IncomingList` renders an "Images (this session only)" section above the text list when `list_images` is non-empty: per item `<img alt=…>` from `image_preview` (fetched once per id, dropped when the id leaves the list), sender, `width×height`, size in KiB, Copy (`copy_image`) and Delete (`remove_image`) buttons with accessible names that include the sender.
- i18n (th + en): keys for the button, section title, and every error label in Global Constraints.

- [ ] **Step 1: Write the failing Vitest tests**: send-image button invokes `send_image` with the device id and shows `sent`; each new error label maps to Thai and English text; image list shows the preview `src` from `image_preview`, calls it once across two polls, Copy/Delete invoke their commands; an empty list renders no section.
- [ ] **Step 2: Run** `pnpm test`. Expected: the new tests fail.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `pnpm test` (coverage ≥ 95%) and `pnpm lint`. Expected: pass.
- [ ] **Step 5: Record** task 9 with `pnpm test`.

### Task 10: Gates, manual run and verification doc

**Files:**

- Create: `docs/verification/PV-25.md`

- [ ] **Step 1: Run each gate on its own**: `pnpm lint`, `pnpm test`, `pnpm build`, and in `src-core`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo cov`. Expected: all green, coverage ≥ 95%.
- [ ] **Step 2: Measure** release binary size: `pnpm tauri build` on `BASE` in a temporary worktree and on the working tree; record both sizes, or record `not measured`.
- [ ] **Step 3: Manual run** (Windows PC + AVD `Galaxy_Tab_A11`): screenshot PC→Android, Copy, paste in an Android app; Chrome "Copy image" PNG/JPEG Android→PC, Copy, paste in Paint; an image over 10 MiB refused on the sender; WebP refused. Mark any step not run as **not verified**.
- [ ] **Step 4: Write** `docs/verification/PV-25.md` (acceptance table, real command output lines, limits, not-verified platforms), run `pnpm exec biome format --write docs/verification/PV-25.md`, diff (whitespace only), `pnpm lint`.
- [ ] **Step 5: Record** task 10 with `pnpm test`.
