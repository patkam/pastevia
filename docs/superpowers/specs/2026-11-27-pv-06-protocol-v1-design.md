# PV-06 — Protocol v1 envelope (design)

## Intent

NFR-03: one typed message envelope that every later layer (transport PV-07,
pairing PV-08, sync engine) shares, with strict validation, ACK and reject.
Acceptance: wrong version, type, UTF-8 or size is rejected; tests pass; real
results and limits are recorded.

## Goals

- A portable Rust module `src-core/src/protocol.rs`: no I/O, no sockets.
- `decode(&[u8]) -> Result<Envelope, Rejection>` and `encode(&Envelope)`.
- Builders for `ack` and `reject` replies.
- Unit tests for every rejection and the 64 KiB boundary.
- `docs/verification/PV-06.md` with real results and limits.

## Non-goals

- No listener on port 47321, no WebSocket, no queue, no timeouts (PV-07).
- No pairing payloads, no TLS, no verified-identity check (PV-08).
- No duplicate/replay window or loop prevention (sync engine).
- No IPC command and no UI change.

## Anti-goals

- Clipboard text must never appear in a rejection, error, log or panic.
  serde_json error text can quote input, so it is mapped to a fixed reason
  and dropped.
- A hostile frame must not crash the app or make it allocate without bound.

## Approaches

- **JSON over serde_json (picked).** Fits WebSocket text frames, the future
  Go relay and web client, and is readable in tests. Thai text stays raw
  UTF-8 (serde_json escapes only control characters, quotes and backslash).
- CBOR or bincode. Smaller frames, but a new dependency, harder to debug,
  and no size need at 64 KiB.
- Pairing scope: option A was picked. `pair.request`, `pair.response` and
  `clipboard.chunk` are known names that are rejected as `unsupported_type`
  until PV-08 and the chunking work define them. Option B (drafting pair
  payloads now) was declined: PV-08 may pick Noise instead of TLS.

## Wire format

```json
{
  "version": 1,
  "messageId": "6f1c…-uuid",
  "originDeviceId": "<32 lowercase hex>",
  "type": "clipboard.sync",
  "sequence": 7,
  "payload": { "mimeType": "text/plain", "size": 21, "text": "สวัสดี\nhi" }
}
```

Types and payloads (unknown fields in a payload are rejected):

| type             | payload                                            |
| ---------------- | -------------------------------------------------- |
| `hello`          | `{}`                                               |
| `clipboard.sync` | `{ mimeType, size, text }`                         |
| `ack`            | `{ messageId }` (the id being acked)               |
| `reject`         | `{ messageId \| null, reason }`                    |
| `ping`, `pong`   | `{}`                                               |
| reserved         | `pair.request`, `pair.response`, `clipboard.chunk` |

## Validation order

Each check returns a `Rejection { message_id: Option<Uuid>, reason }`; the
message id is filled when the envelope got far enough to read it.

1. Frame longer than `MAX_FRAME` → `too_large`, before any parsing.
   `MAX_FRAME = 6 × 64 KiB + 4 KiB`: the worst-case JSON escape of 64 KiB of
   text (`\u0000` is 6 bytes) plus the envelope.
2. Not valid UTF-8 → `invalid_utf8`.
3. Not JSON, or envelope fields missing or of the wrong type → `malformed`.
4. `version != 1` → `unsupported_version`.
5. Reserved type → `unsupported_type`; any other unknown type →
   `unknown_type`.
6. `originDeviceId` fails `discovery::is_device_id`, or the payload does not
   match its type → `malformed`.
7. `clipboard.sync`: `mimeType != "text/plain"` → `unsupported_mime`;
   `text` longer than 65 536 UTF-8 bytes → `too_large`; `size` differs from
   the byte length of `text` → `malformed`.

Reasons go on the wire as the snake_case strings above.

## Left to the builder

Internal type layout (one envelope struct plus a body enum is expected),
test names, and the exact `MAX_FRAME` arithmetic as a named constant.
