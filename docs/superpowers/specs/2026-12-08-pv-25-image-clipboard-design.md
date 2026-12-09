# PV-25 — Image clipboard and chunking: design

Date: 2026-12-08. Ticket: PV-25 (NFR-03). Depends on PV-23.

## Intent

The owner wants to copy an image on one device and paste it on the other,
between the Windows PC and the Android emulator they test on. NFR-03 says
limits are set per `mimeType` and that images use chunking. The ticket's
acceptance criteria:

- a supported image can be sent;
- an oversized image is rejected;
- real test results and real limits are recorded.

## Goals

- Send the image on the clipboard from Windows to Android and from Android to
  Windows, with the existing manual send (pick a paired device, press send).
- The receiver shows a preview of each received image in the Received area and
  a Copy button that writes the image to its own clipboard.
- Images travel in `clipboard.chunk` messages over the existing TLS WebSocket
  link, each frame within today's `MAX_FRAME`.
- Supported types: `image/png` and `image/jpeg`. Limit: 10 MiB of encoded image
  per transfer, and 40,000,000 pixels (width × height).
- Oversized, unsupported or malformed images are refused on the sender before
  anything is sent, and again on the receiver.

## Non-goals

- No image adapter for macOS, Linux or iOS in PV-25. On those platforms the
  image send command returns a fixed "images not supported on this device"
  error; receiving still works where the receive path is shared Rust code, but
  Copy returns the same error. Nothing is claimed as tested there.
- No auto-sync of images. The clipboard watcher and `AutoSync` stay text-only.
- No images in the on-disk history. Received images live in memory only and
  are gone when the app exits.
- No rich text, files, GIF/WebP or animated images (PV-31 covers the spike).
- No resume of a broken transfer: a broken link fails the send.

## Anti-goals

- A received image must never reach disk in plaintext, including the Android
  clipboard hand-off (see "Android write").
- A peer must not be able to make the receiver allocate without bound: no
  frame-limit increase, one transfer at a time per connection, declared size
  checked before any buffer grows, pixel count checked before any decode.
- No image bytes in logs or `Debug` output (same rule as text today).

## Constraints

- AGENTS.md: Windows minimum first; Rust native APIs behind traits; validate all
  external data; Tauri IPC allow-list; no code comments; coverage ≥ 95% for
  both `pnpm test` and `cargo cov`; no claims of testing on platforms not run.
- Hardware: one Windows 11 PC and AVD `Galaxy_Tab_A11` (Android 15, API 35,
  x86_64). No physical Android device.
- Android reads the clipboard only while the app is in the foreground (PV-19);
  the manual send button satisfies this.
- Peers that do not know `clipboard.chunk` answer `reject` with
  `unsupported_type`; the sender maps that to a clear "device does not support
  images" error. `VERSION` stays 1.

## Approaches

| Approach                                                                             | Trade-off                                                                                               | Verdict                         |
| ------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------- | ------------------------------- |
| A. One large `clipboard.sync` frame with base64 image, `MAX_FRAME` raised to ~14 MiB | Least code; contradicts NFR-03 chunking; every connection must then accept 14 MiB frames, text included | Rejected                        |
| B. `clipboard.chunk` JSON messages, base64 chunks under today's `MAX_FRAME`          | Reuses the JSON/TLS path and the reserved type; ~33% base64 overhead                                    | **Picked by the owner**         |
| C. Binary WebSocket frames for chunk data                                            | Saves the base64 overhead; needs a second decode path next to JSON                                      | Rejected: not worth it on a LAN |

## Design

### Wire format (`protocol.rs`)

`clipboard.chunk` moves from `RESERVED` to `KNOWN`. Every chunk is its own
envelope (own `messageId`, increasing `sequence`) with this payload:

```text
{
  "transferId": "<uuid>",
  "index": 0,
  "count": 3,
  "mimeType": "image/png",
  "size": 123456,
  "data": "<base64, standard alphabet, padded>"
}
```

- Chunk data is at most 48 KiB before base64 (`CHUNK_BYTES = 48 * 1024`), so a
  chunk frame stays well under `MAX_FRAME` (≈ 388 KiB).
- `decode` validates each chunk on its own: `mimeType` in the allow-list
  (else `unsupported_mime`), `size` ≤ `MAX_IMAGE_BYTES` (10 MiB, else
  `too_large`), `size` > 0, `count == ceil(size / CHUNK_BYTES)`,
  `index < count`, `data` valid base64, decoded length == `CHUNK_BYTES` for
  every chunk but the last, and exactly the remainder for the last (else
  `malformed`).
- `Body::ClipboardChunk { transfer_id, index, count, mime, size, data }`;
  `Debug` prints lengths and indexes only.
- `Reason` gains no new variants.

### Sending (`sync.rs`)

`send_image_once(link, own_id, image, cfg)` mirrors `send_once`:
check limits before sending → `greet` → send every chunk in order → wait for
one reply whose `message_id` is the `transferId`: `ack` → done; `reject` →
mapped error. The reply wait uses `reply_timeout` after the last chunk. The
caller's `send_to`-style wrapper reuses `send_first`, the fingerprint check and
`last_good`, with its own limit `IMAGE_SEND_LIMIT = 60 s` instead of the 10 s
text `SEND_LIMIT` (14 MiB of base64 over the emulator NAT can exceed 10 s).
New labels: `"image exceeds 10 MiB"`, `"unsupported image"`,
`"device does not support images"`.

The first chunk's envelope `messageId` equals the `transferId`, so a receiver
that rejects chunk 0 during `decode` (an old peer answering
`unsupported_type`, or any decode failure) already replies with the
`transferId`. Today's WebSocket layer replies and then closes the link on a
decode failure; the sender therefore treats a send or receive error during the
transfer by trying one `recv` with `reply_timeout`: a `reject` for the
`transferId` still buffered on the link maps to its reason (so an old peer
yields "device does not support images"), anything else maps to the existing
offline / no-reply labels.

### Receiving (`transport.rs`)

`receive` keeps one optional in-progress transfer per connection:

- index 0 starts a transfer (replacing nothing: a new index 0 while one is
  open is `malformed`); the buffer is reserved for the declared `size` only
  after `decode` has validated it.
- each next chunk must have the same `transferId`, `count`, `mimeType`, `size`
  and `index == previous + 1`; otherwise reply `reject(malformed)` with
  `message_id = transferId` and close the link, the same as a decode failure
  today. Any error during a transfer closes the link and drops the buffer.
- chunks are not acked individually; after the last chunk the assembled bytes
  go through the image check (below), then to the delivery channel, then
  `ack(transferId)`. A failed check replies `reject` with the check's reason.
- the existing per-frame timeout (`heartbeat + reply_timeout`) also bounds a
  stalled transfer; the link closes and the buffer drops.

The delivery channel carries an enum `Delivery::Text { id, text }` /
`Delivery::Image { id, image }` instead of `(Uuid, String)`.

### Image check (new module `image.rs`)

`Image { mime, bytes, width, height }` built only through
`Image::check(mime, bytes)`:

- mime in `{image/png, image/jpeg}` and magic bytes match the mime;
- `bytes.len()` ≤ `MAX_IMAGE_BYTES`;
- dimensions read from the header only (`image` crate `into_dimensions`), and
  `width * height` ≤ `MAX_PIXELS` (40,000,000) before any full decode.

Used by the sender (after reading the clipboard), the receiver (after
assembly) and the Copy command (before decoding to RGBA on desktop).

### Received images in memory (`sync.rs`)

`Images` store next to `Inbox`: at most `IMAGE_CAP = 5` entries
(`id`, `from`, `mime`, `size`, `width`, `height`, bytes), oldest dropped first,
never written to disk, cleared by the existing "clear" action. `Sink` pushes
images there and never passes them to `AutoSync` or the text writer.

### Clipboard adapters

The `Clipboard` trait gains `read_image()` and `write_image(&Image)`, with
`ClipboardError::Empty` when the clipboard has no image.

- **Windows (desktop):** `arboard` with the `image-data` feature. Read:
  `get_image()` (RGBA) → encode PNG with the `image` crate → `Image::check`.
  Write: decode PNG/JPEG to RGBA → `set().exclude_from_cloud().image(..)`.
  macOS/Linux `SystemClipboard` return `Unavailable("not supported")` for
  images in PV-25.
- **Android:** new plugin commands `readImage` and `writeImage` in
  `PasteviaPlugin.kt`.
  - Read: first clip item with a `content://` URI whose type is `image/png` or
    `image/jpeg`; read at most `MAX_IMAGE_BYTES + 1` bytes; return
    `{ mime, data: base64 }`. Rust checks it again.
  - Write: an in-memory `ContentProvider` (not exported, read permission
    granted per URI) holds the last copied image's bytes and serves them through
    a pipe; `ClipData.newUri` puts its URI on the clipboard. The bytes are lost
    when the process dies, so a paste after that fails instead of reading a
    file. No file is written.
- **iOS:** returns "images not supported on this device".

### Tauri commands and UI

- `send_image(id)`: Rust reads the clipboard image itself, checks it, sends
  it. No image bytes cross IPC from the UI to Rust.
- `list_images()`: metadata only (`id`, `from`, `mime`, `size`, `width`,
  `height`) for the 2-second poll.
- `image_preview(id)`: one `data:` URL for that image; the UI fetches it once
  per id and keeps it while the item exists. CSP already allows
  `img-src 'self' data:`.
- `copy_image(id)`, `remove_image(id)`.
- Each new command gets an autogenerated permission and an allow-list entry
  in `capabilities/default.json`.
- UI: next to each device's Send button, a "Send clipboard image" button.
  Received area: an "Images (this session only)" list above the text history,
  each item with the preview, sender, size, Copy and Delete. Thai and English
  strings for every new label and error.

### Dependencies

- `arboard` feature `image-data` (desktop only).
- `image` with `default-features = false, features = ["png", "jpeg"]`.
- `base64` (already in the lock file transitively; declared directly).

## Tests (by layer)

- `protocol`: chunk round-trip; each rejection (`unsupported_mime`,
  `too_large`, wrong `count`, `index ≥ count`, short/long chunk, bad base64);
  `Debug` hides data.
- `image`: PNG and JPEG accepted; mime/magic mismatch, empty, over 10 MiB,
  over 40 MP header (a tiny crafted header) rejected without decoding.
- `transport`/`sync` (loopback TLS, as today): Windows-style send/receive of a
  multi-chunk image; out-of-order chunk, changed `transferId`, second index 0,
  stall until timeout; peer without chunk support → "device does not support
  images"; a text send to the same receiver still works after an image (a new connection, as `send_to` dials per send).
- `Images` store: cap, clear, never touches history or `AutoSync`.
- Clipboard: `MemoryClipboard` image methods; `#[ignore]` real Windows
  clipboard round-trip; Android instrumented test for the in-memory provider
  (`readImage`/`writeImage` round-trip) on the emulator.
- UI (Vitest): send-image button calls `send_image`; image list renders
  previews, Copy and Delete call their commands; error codes map to strings.
- Manual run on Windows + emulator for the verification doc, including an
  oversized image.

## Decided by the owner after review

- Android test source: Chrome "Copy image" on the AVD, using a PNG or JPEG.
  If that does not put a `content://` PNG/JPEG clip on the clipboard, Android
  to PC is recorded as **not verified**; the PV-20 share target is not
  extended to images.
- Windows read: `arboard` RGBA re-encoded as PNG. A photo whose PNG exceeds
  10 MiB is refused with "image exceeds 10 MiB"; files copied in Explorer
  (`CF_HDROP`) are not images and give the "no image on clipboard" error. No
  Win32 `PNG`/`JFIF` reader in PV-25.

## Left to the builder

- Exact module split and names inside the rules above.
- Exact Thai/English wording.
- How the Android provider streams bytes (pipe helper of choice).

## Calls made by the agent (not decided by the owner)

- PNG + JPEG only; 10 MiB; 40 MP; 48 KiB chunks; 5 images in memory.
- No hash field: TLS already authenticates every frame, and size/count/index
  checks catch reassembly errors.
- macOS/Linux/iOS refuse images with a fixed error instead of shipping
  untested adapters.
- Android Copy uses an in-memory provider so "memory only" also holds on the
  device that receives.
