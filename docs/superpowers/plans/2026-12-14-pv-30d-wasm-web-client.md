# PV-30d WASM Crate and Web Client Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A browser page, served by the relay, that holds a device identity,
logs in to the relay over WebSocket, pairs with a desktop through a relay
room (as the C22 initiator), and sends and receives text over the same
pinned TLS 1.3 links as the apps.

**Architecture:** The relay link multiplexer (frames, links, rooms, the
routing pin check) moves from `src-core` into `pastevia-proto`, so the
browser runs the same routing code as the desktop. A new WASM crate
`src-core/wasm` (`pastevia-wasm`) holds a natively testable browser session
(`WebSession`) over the proto multiplexer, a `Timer` trait for the browser's
timers, the text send and receive exchange and the browser pairing
initiator; a thin `wasm-bindgen` glue file exposes it to JavaScript. The
page (`src-web-client/`, React and TypeScript) owns the WebSocket,
IndexedDB, the Web Lock and the clipboard, and only moves bytes into and
out of WASM.

**Tech Stack:** Rust 2024, pastevia-proto (rustls 0.23, ring 0.17,
tokio-rustls 0.26, tokio `sync`/`io-util`), wasm-bindgen 0.2.130 (pinned to
the installed `wasm-bindgen-cli`), wasm-bindgen-futures, js-sys,
wasm-bindgen-test with ChromeDriver 158; React 19, TypeScript 6, Vite 8,
Vitest 5, fake-indexeddb (dev only).

**Spec:** `docs/superpowers/specs/2026-12-14-pv-30-web-client-design.md`
(Parts 1, 2 and 6; Browser session on the relay; Pairing through the relay,
Browser (initiator), C3-B, C5, C8 to C13, C15, C19 to C21; Normal links;
Web client UI; Errors and limits; Tests, "WASM crate", "Browser pairing",
"Web UI").

This is plan 4 of 5 for PV-30: 30a relay (`c96586e`), 30b shared crate and
30c room pairing in Rust (`6042374`), 30d WASM and web client, 30e desktop
UI, IPC, C17, auto sync skipping web peers and verification.

## Decisions this plan makes (builder's calls in the spec)

- Folders: the WASM crate is `src-core/wasm/` (a member of the `src-core`
  workspace, so one `Cargo.lock` and `cargo cov --workspace` cover it); the
  page is `src-web-client/`; its build output is `dist-web/`.
- Timers: proto stays timer-free. The WASM crate defines
  `Timer` with an associated `Sleep` future, so native tests use tokio and
  the browser uses `setTimeout`, and `Send` is kept wherever the timer's
  future is `Send`.
- Spawning: the proto multiplexer takes an `Arc<dyn Spawn>`; `src-core`
  passes a `tokio::spawn` spawner, the browser
  `wasm_bindgen_futures::spawn_local`.
- The text exchange of the browser (greet, `clipboard.sync` plus `ack`,
  `ping`/`pong`, duplicate ids dropped) is written once in the WASM crate
  over proto's `Envelope`. `src-core`'s sender and receiver (outbox, images,
  tokio time) stay where they are; no security check lives in either.
- Pending pins (C5) live in WASM memory only and are never written to
  IndexedDB, so "deleted at every page load" holds by construction; the
  trusted pin is written by the page after `pair` resolves.
- The web client copies the few strings and components it needs; it does
  not import `src-app`.

## Global Constraints

- AGENTS.md: no comments in code or config files, tool directives
  (`#[allow(...)]`, `biome-ignore`, `/// <reference ...>`) excepted.
- No security logic is copied (spec Part 1): TLS configurations, the
  verifier, the pairing string, the proofs, the room exchange, the frame
  codec and the routing pin check exist once, in `pastevia-proto`.
- `pastevia-proto` keeps no timers and no sockets and builds for
  `wasm32-unknown-unknown`.
- Relay wire: TCP frames are a 4-byte big-endian length then the body; one
  WebSocket binary message carries one body without the length. Kinds:
  HELLO 1, SEND 2, DELIVER 3, PING 4, PONG 5, NACK 6, ROOM_OPEN 7,
  ROOM_JOIN 8, ROOM_PEER 9, ROOM_ERROR 10, CHALLENGE 11 (+ 32-byte nonce),
  AUTH 12 (+ certificate DER + 64-byte signature `r || s`). WebSocket path
  `/v1/ws`.
- AUTH signature (C4): ECDSA P-256 SHA-256 by the device key over
  `"pastevia-relay-auth-v1" || 0x00 || nonce || origin`, `origin` the
  page's UTF-8 origin, signature in the fixed 64-byte form.
- Pairing (browser side): the browser is always the initiator (C15); one
  join and one dial per click, no retry (C3-B); hard deadline
  `ROOM_DEADLINE` (120 s) from the click to both confirms (C19); C8 is
  checked by `initiate_room`; `s` lives only in `RoomSecret`.
- Text limit 64 KiB in UTF-8 bytes (`MAX_TEXT_BYTES`), checked before
  sending on the page and in WASM.
- No received or sent text in `localStorage`, IndexedDB or logs; IndexedDB
  holds only the identity, the trusted pins and the SHA-256 of used room
  codes.
- Existing tests keep passing unchanged; a test that must change is
  reported with the reason.
- Gates. From `src-core`: `cargo fmt --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo cov`
  (at least 95 % lines), `cargo build -p pastevia-proto --target
  wasm32-unknown-unknown`, `cargo clippy -p pastevia-proto --target
  wasm32-unknown-unknown -- -D warnings`, and, new in this plan,
  `cargo clippy -p pastevia-wasm --target wasm32-unknown-unknown -- -D
  warnings` and the headless run of Task 5. From the root: `pnpm lint`,
  `pnpm test` (at least 95 % for `src-app` and `src-web-client`),
  `pnpm build`, `pnpm build:web`. From `relay`: `gofmt -l .`,
  `go vet ./...`, `go test -coverprofile=cover.out ./...` (at least 95 %).
  Baseline: `cargo test` 501 + 41 = 542 passed, 14 ignored; `pnpm test`
  156 passed.
- Only Chrome runs headless here; Edge and the manual run are 30e.

## Review Focus

1. Room-peer frames reach the browser's pinned accept path, or a link from
   a pinned device is taken while a pairing runs, because the moved router
   behaves differently in WASM. Task 1 keeps every `src-core` room test
   unchanged; Task 4 `room_peer_never_reaches_browser_receiver`.
2. A pairing survives a WebSocket drop and continues on the next session
   (C3-B). Task 4 `dropped_session_cancels_pairing` and
   `frames_from_a_later_session_are_ignored`.
3. A pairing string is used twice across a reload (C20), or the code hash
   is stored after `ROOM_JOIN` was sent. Task 6
   `used_code_is_refused_after_reload` and `code_hash_is_stored_before_pair`.
4. The signed AUTH message could pass as a TLS 1.3 CertificateVerify input
   (A3), or the Go relay rejects the Rust signature format. Task 2
   `auth_message_never_starts_like_certificate_verify` and Go
   `TestAuthFixtureFromRust`.
5. The built page breaks under the relay's CSP (inline script or style, a
   `data:` URL, an external font). Task 6
   `built_page_has_no_inline_code_or_data_urls`.

---

### Task 1: Relay multiplexer in proto

**Files:**

- Create: `src-core/proto/src/relay.rs`
- Modify: `src-core/proto/src/lib.rs` (`pub mod relay;`),
  `src-core/proto/Cargo.toml` (tokio feature `sync`),
  `src-core/src/transport/relay.rs` (keeps `connect`, the length-prefixed
  `read_frame`/`write_frame`, `run_session`, `Cleanup`, `RelayControl`,
  `run_relay` and `RelayLinks`; re-exports the moved items)

**Interfaces:**

- Produces, in `pastevia_proto::relay`:

```text
pub enum Frame { Hello(Vec<[u8;32]>), Send([u8;32], Vec<u8>), Deliver([u8;32], Vec<u8>),
                 Ping, Pong, Nack([u8;32], u8), RoomOpen([u8;8]), RoomJoin([u8;8]),
                 RoomPeer([u8;32]), RoomError(u8), Challenge([u8;32]),
                 Auth { cert: Vec<u8>, sig: [u8;64] } }
pub fn encode(f: &Frame) -> Vec<u8>;                 // kind byte + body
pub fn decode(body: &[u8]) -> io::Result<Frame>;     // InvalidData on any malformed body
pub trait Spawn: Send + Sync { fn spawn(&self, task: Pin<Box<dyn Future<Output = ()> + Send>>); }
pub struct Mux;   // the former Session + Table: outgoing queue, links, accepted queue, room
impl Mux {
    pub fn new(spawn: Arc<dyn Spawn>) -> (Mux, mpsc::Receiver<Frame>);
    pub fn route(&self, f: Frame, pins: &dyn PinSet,
                 on_accept: &dyn Fn(Fingerprint, DuplexStream), on_nack: &dyn Fn([u8;32], u8));
    pub fn dial(&self, peer: Fingerprint) -> DuplexStream;
    pub fn open_room(&self, code: &RoomCode) -> Result<Room, TransportError>;
    pub fn join_room(&self, code: &RoomCode) -> Result<Room, TransportError>;
    pub fn end(&self);                               // what Cleanup does to the table
    pub fn is(&self, other: &Mux) -> bool;           // same session
}
pub struct Room;  // peer(), accept(), dial(), Drop — unchanged from 30c
pub const MAX_FRAME, MAX_HELLO, MAX_CHUNK, MAX_ACCEPTED, LINK_QUEUE, ROLE_DIALER, ROLE_ACCEPTOR;
```

- `Mux` is `Clone` (it is the former `Session`). `RelayLinks` keeps
  `Mutex<Option<Mux>>` and its nack map; `RelayLinks::dial` wraps
  `Mux::dial` with `dial_stream`. `crate::transport::relay` re-exports
  `Frame`, `Room` and the constants, so every existing caller and test
  compiles unchanged.

- [ ] **Step 1: Write the failing tests** in `proto/src/relay.rs`:
  - `frames_round_trip`: every variant of `Frame`, including
    `Challenge([9; 32])` and `Auth { cert: vec![1, 2, 3], sig: [4; 64] }`,
    gives itself back through `decode(&encode(..))`.
  - `challenge_and_auth_bytes`: `encode(&Frame::Challenge([9; 32]))` is
    `[11]` then 32 nines; `encode(&Auth { cert: vec![1, 2, 3], sig: [4; 64] })`
    is `[12, 1, 2, 3]` then 64 fours.
  - `malformed_auth_and_challenge_are_rejected`: `decode` gives
    `InvalidData` for `[11]` + 31 bytes, `[11]` + 33 bytes, `[12]` + 64
    bytes (empty certificate) and `[12]` + 10 bytes.
  - `mux_runs_on_any_spawner`: a `Mux` built with a spawner that pushes
    tasks into a `Vec` and runs them on a current-thread runtime routes a
    `Deliver` for a pinned id to `on_accept` with the payload readable on
    the stream.
- [ ] **Step 2: Run** `cargo test -p pastevia-proto relay` — Expected: FAIL
      to compile (`relay` module missing).
- [ ] **Step 3: Move the code.** Move the frame constants, `Frame`, the
      body encoding and decoding, `Table`, `RoomEvent`, `RoomState`,
      `Session` (renamed `Mux`), `Room`, `room_reason`, `route_room`,
      `open`, `pump` and `route` into `proto/src/relay.rs`. `route` takes
      `&dyn PinSet` for `&Peers` and calls `on_nack` where it stored into
      `RelayLinks::nacks`; `pump` is started through `Spawn`. In `src-core`,
      `write_frame` and `read_frame` become the 4-byte length plus
      `encode`/`decode`, with the `MAX_FRAME` check where it is now;
      `run_session` builds the `Mux` with a tokio spawner, stores it in
      `RelayLinks`, routes with `&peers`, and `Cleanup` calls `Mux::end`.
      `Frame::Challenge` and `Frame::Auth` on the TCP port are routed as
      unknown frames (ignored), as the Go relay never sends them there.
- [ ] **Step 4: Run** `cargo test` — Expected: 542 existing tests plus the
      4 new ones pass, none changed; then the proto wasm build and wasm
      clippy — Expected: clean.

### Task 2: Relay login signature

**Files:**

- Modify: `src-core/proto/src/relay.rs`
- Create: `relay/testdata/rust-auth.json`
- Modify: `relay/web_test.go` (one test)

**Interfaces:**

- Produces, in `pastevia_proto::relay`:

```text
pub const AUTH_LABEL: &[u8] = b"pastevia-relay-auth-v1";
pub fn auth_message(nonce: &[u8; 32], origin: &str) -> Vec<u8>;
pub fn auth_frame(identity: &Identity, nonce: &[u8; 32], origin: &str) -> Result<Frame, TransportError>;
```

`auth_frame` signs with `ring::signature::EcdsaKeyPair::from_pkcs8(
  &ECDSA_P256_SHA256_FIXED_SIGNING, ..)` over `identity.key()` and returns
`Frame::Auth { cert: identity.cert.to_vec(), sig }`; a signing failure is
`TransportError::Io`.

- [ ] **Step 1: Write the failing tests:**
  - `auth_message_layout`: for nonce `[7; 32]` and origin
    `https://relay.example`, the message is `AUTH_LABEL`, `0x00`, the
    nonce, then the origin bytes, 22 + 1 + 32 + 21 bytes long.
  - `auth_message_never_starts_like_certificate_verify`: with nonce
    `[0x20; 32]` and origin `" ".repeat(64)`, the first 64 bytes are not
    all `0x20` and the first byte is `b'p'`.
  - `auth_signature_verifies_with_the_certificate_key`: the `sig` of
    `auth_frame` verifies with `ring::signature::UnparsedPublicKey::new(
    &ECDSA_P256_SHA256_FIXED, public_key)` over `auth_message`, where
    `public_key` is the key pair's `public_key()`; a changed origin or
    nonce fails to verify.
  - `rust_auth_fixture_verifies`: reads `../../relay/testdata/rust-auth.json`
    (`cert`, `nonce`, `origin`, `sig` as hex) and verifies it as above, so
    the fixture the Go test reads is a real Rust signature.
  - Go, in `relay/web_test.go`: `TestAuthFixtureFromRust` loads the same
    file, builds the AUTH body `[12] || cert || sig`, and checks
    `verifyAuth(body, nonce, origin)` returns `sha256(cert)` with no error;
    with the origin changed it returns `errAuth`.
- [ ] **Step 2: Run** `cargo test -p pastevia-proto auth` and
      `go test -run TestAuthFixtureFromRust ./...` — Expected: FAIL.
- [ ] **Step 3: Implement** the three items, generate the fixture once with
      a throwaway test run (identity from `Identity::generate()`, nonce
      `[7; 32]`, origin `https://localhost`), write it to
      `relay/testdata/rust-auth.json`, and remove the throwaway code.
- [ ] **Step 4: Run** both commands, then the Go gates — Expected: PASS,
      Go total at least 95 %.

### Task 3: WASM crate and browser session

**Files:**

- Create: `src-core/wasm/Cargo.toml`, `src-core/wasm/src/lib.rs`,
  `src-core/wasm/src/timer.rs`, `src-core/wasm/src/pins.rs`,
  `src-core/wasm/src/session.rs`, `src-core/wasm/src/text.rs`,
  `src-core/wasm/tests/switch/mod.rs` (test relay)
- Modify: `src-core/Cargo.toml` (`members = ["proto", "wasm"]`,
  `default-members` gains `"wasm"`), `src-core/.cargo/config.toml` (cov
  ignore regex gains `wasm.src.glue\.rs$`)

**Interfaces:**

- `Cargo.toml`: `crate-type = ["cdylib", "rlib"]`; dependencies
  `pastevia-proto`, `wasm-bindgen = "=0.2.130"`, `wasm-bindgen-futures`,
  `js-sys`, `futures-util`, `tokio` (`sync`, `io-util`, `macros`), `uuid`,
  `serde`, `serde_json`, `ring`; dev-dependencies `tokio` (`rt`,
  `macros`, `time`), `pastevia = { path = ".." }`, `wasm-bindgen-test`.
- Produces:

```text
pub trait Timer: Clone + 'static { type Sleep: Future<Output = ()>; fn sleep(&self, d: Duration) -> Self::Sleep; }
pub async fn within<T: Timer, F: Future>(timer: &T, d: Duration, f: F) -> Option<F::Output>;
pub struct WebPins;  // PinSet; trusted (Fingerprint, name) list plus in-memory pending
impl WebPins { pub fn new(trusted: Vec<(Fingerprint, String)>) -> Self; pub fn trusted(&self) -> Vec<(Fingerprint, String)>;
               pub fn add_pending(&self, fp: Fingerprint, name: String); pub fn promote(&self, fp: &Fingerprint) -> bool;
               pub fn drop_pending(&self, fp: &Fingerprint); }
pub enum Event { Received { from: String, from_id: String, text: String }, Ready, Closed }
pub struct WebSession<T: Timer>;
impl<T: Timer> WebSession<T> {
    pub fn new(identity: Identity, pins: WebPins, origin: String, timer: T,
               spawn: Arc<dyn Spawn>, out: Box<dyn Fn(Vec<u8>)>, events: Box<dyn Fn(Event)>) -> Self;
    pub fn receive(&self, message: &[u8]);       // one WebSocket binary message
    pub fn closed(&self);                        // the WebSocket ended: Mux::end, epoch + 1, Event::Closed
    pub async fn keepalive(&self);               // PING every PING_AFTER while the epoch lasts
    pub async fn send_text(&self, to: Fingerprint, text: String) -> Result<(), &'static str>;
}
```

- Behaviour: the first message of a session must be `Challenge`; the
  session answers `auth_frame` then `Hello` with the trusted pins and sends
  `Event::Ready`; any other first message, or a malformed one, closes the
  session (`out` is not called). Later messages go to `Mux::route` with
  `WebPins` as the pin set; accepted links run the text receiver.
- `send_text` labels: `"text too large"` (over `MAX_TEXT_BYTES`, nothing
  dialed), `"relay not connected"` (no session), `"device offline"` (NACK
  reason 1), `"device not trusted"` (TLS or fingerprint failure),
  `"no reply"` (no `ack` within the reply timeout), `"send failed"` (any
  other). Connect timeout 10 s, reply timeout 10 s, as `Config::default()`.
- Text receiver: greet (`Hello` both ways), then `Ping` gets `Pong`,
  `ClipboardSync` gets `Ack` and one `Event::Received` unless its message id
  is among the last 256 seen, any other body gets
  `Reject { reason: UnsupportedType }`; it ends when nothing arrives within
  heartbeat + reply timeout.

- [ ] **Step 1: Write the failing tests** (native, `#[tokio::test]`, a tokio
      timer, over `tests/switch`, an in-memory relay that answers
      `Challenge`, checks `Auth` with the same verification as Go (ring,
      fixed form), switches `Send` to `Deliver` between registered ids,
      sends `Nack(id, 1)` for an unknown id, and can host a `src-core`
      relay session through the length-prefixed framing):
  - `session_logs_in_and_says_hello`: the switch sees `Auth` that verifies
    for origin `https://localhost`, then `Hello` listing exactly the trusted
    pins; the page gets `Event::Ready`.
  - `wrong_first_message_closes_the_session`: a `Ping` before `Challenge`
    produces no outgoing message.
  - `text_reaches_a_desktop_and_is_acked`: a `WebSession` sends Thai
    multi-line text to a `src-core` session that pins it; the desktop
    `Sink` receives it once and `send_text` returns `Ok`.
  - `desktop_text_reaches_the_page_once`: the desktop sends with
    `send_relay`; the page gets one `Event::Received` with the desktop's
    pinned name; the same message id sent again gives no second event.
  - `unpinned_sender_is_dropped`: a session whose id is not in `WebPins`
    dials the page; no event, no accepted link.
  - `pending_pin_is_not_trusted`: after `add_pending`, the TLS verifier of
    `Tls::pinned(.., pins)` refuses that id and `Hello` (after `closed` and
    a new `Challenge`) does not list it.
  - `oversize_text_is_refused_before_dialing`: 64 KiB + 1 byte gives
    `"text too large"` and the switch sees no `Send`.
  - `offline_device_is_reported`: sending to an id the switch does not know
    gives `"device offline"`.
  - `closed_session_refuses_sends`: after `closed`, `send_text` gives
    `"relay not connected"`.
- [ ] **Step 2: Run** `cargo test -p pastevia-wasm` — Expected: FAIL to
      compile.
- [ ] **Step 3: Implement** `timer.rs`, `pins.rs`, `session.rs`, `text.rs`.
      `within` races the future against `timer.sleep(d)` with
      `futures_util::future::select`.
- [ ] **Step 4: Run** `cargo test -p pastevia-wasm`, then every Rust gate —
      Expected: PASS, `cargo cov` at least 95 %.

### Task 4: Browser pairing initiator

**Files:**

- Create: `src-core/wasm/src/pair.rs`
- Modify: `src-core/wasm/src/session.rs` (epoch), `src-core/wasm/src/lib.rs`

**Interfaces:**

- Consumes: `pastevia_proto::room::{parse_pairing_string, RoomArming,
  initiate_room, confirm_room, ROOM_DEADLINE, RoomReason}`, `Mux::join_room`,
  `Room::{peer, dial}`, `link::{tls_client, PairingLink}`, `Tls::new(..,
  Trust::Pairing)`.
- Produces:

```text
pub fn room_code_hash(pairing: &str) -> Option<String>;   // hex SHA-256 of the 8 code bytes; None if the string is invalid
impl<T: Timer> WebSession<T> {
    pub async fn pair(&self, pairing: &str, name: &str) -> Result<(String, String), &'static str>;   // (peer id hex, peer name)
    pub(crate) async fn pair_within(&self, pairing: &str, name: &str, limit: Duration) -> Result<(String, String), &'static str>;
}
```

- Steps of `pair_within`: parse (invalid gives `"check the pairing code"`
  with nothing sent); remember the epoch; `join_room`; then, inside one
  `within(limit, ..)`: `peer()`, `dial()`, pairing-mode `tls_client`,
  `PairingLink::new`, `initiate_room` with `RoomArming { own, peer, code,
  secret }` and `name`, `add_pending(peer, desktop name)`, `confirm_room`,
  `promote`. Any error after `add_pending` calls `drop_pending`. An epoch
  change at any point ends it as `"pairing cancelled"`.
- Error strings (C12): `Room(Unknown)` `"pairing code not found"`,
  `Room(Taken)` `"pairing code already used"`, `Room(Expired | Ended)`
  `"pairing expired"`, `Room(SecondLink | Other)` and every other error
  `"pairing failed"`, `Protocol` and `Mismatch` `"wrong pairing code or
  device"`, deadline `"pairing timed out"`, no session
  `"relay not connected"`.

- [ ] **Step 1: Write the failing tests** (native, the browser against the
      real desktop responder `pastevia_lib::transport::room::pair_web`
      hosted on the Task 3 switch):
  - `browser_and_desktop_pair_as_web`: the page gets
    `(desktop id, "desk")`, `WebPins::trusted` lists it, and the desktop's
    `Peers` holds the browser with `Kind::Web` and the browser's name.
  - `invalid_string_sends_nothing`: `"0123-457Z"` gives
    `"check the pairing code"` and the switch sees no frame.
  - `wrong_secret_pins_nothing`: the last character changed gives
    `"wrong pairing code or device"`; neither side has a pin or pending pin.
  - `withheld_proof_r_times_out`: a switch-side responder that reads
    `proof_I` and never answers; `pair_within` with 300 ms gives
    `"pairing timed out"` before 2 s and no pending pin remains.
  - `dropped_session_cancels_pairing`: `closed()` while waiting for
    `ROOM_PEER` gives `"pairing cancelled"`, and no second `ROOM_JOIN` or
    `Send` follows on the next session.
  - `frames_from_a_later_session_are_ignored`: a `RoomPeer` delivered after
    `closed()` and a new login does not resume the pairing.
  - `room_errors_map_to_fixed_strings`: injected `RoomError(1)`, `(2)`,
    `(3)` and `(9)` give the four strings above.
  - `room_peer_never_reaches_browser_receiver`: during the pairing, a
    `Deliver` from the room peer with an acceptor-role link id gives no
    `Event::Received` and no accepted link, even with the desktop already
    trusted.
  - `room_code_hash_is_stable`: the same string in lower case with `O` for
    `0` gives the same hash; an invalid string gives `None`.
- [ ] **Step 2: Run** `cargo test -p pastevia-wasm pair` — Expected: FAIL.
- [ ] **Step 3: Implement** `pair.rs`.
- [ ] **Step 4: Run** every Rust gate — Expected: PASS.

### Task 5: wasm-bindgen glue, build and headless test

**Files:**

- Create: `src-core/wasm/src/glue.rs`, `src-core/wasm/tests/browser.rs`
- Modify: `src-core/.cargo/config.toml` (`[target.wasm32-unknown-unknown]
  runner = "wasm-bindgen-test-runner"`), `package.json` (scripts
  `build:wasm`), `.gitignore` (`src-web-client/pkg/`, `dist-web/`),
  `AGENTS.md` (the new gate lines)

**Interfaces:**

- Produces, for JavaScript (`wasm-bindgen --target web` into
  `src-web-client/pkg/`):

```text
export function generate_identity(): Uint8Array;
export function identity_device_id(identity: Uint8Array): string;   // 64 hex; throws on bad bytes
export function room_code_hash(pairing: string): string | undefined;
export class Client {
  constructor(identity: Uint8Array, pins: string /* JSON [{ id, name }] */, origin: string,
              send: (frame: Uint8Array) => void, onEvent: (event: object) => void);
  receive(frame: Uint8Array): void;
  closed(): void;
  send_text(to: string, text: string): Promise<void>;            // rejects with the Task 3 label
  pair(pairing: string, name: string): Promise<{ id: string, name: string }>;   // rejects with the Task 4 string
}
```

Events reach `onEvent` as `{ type: "ready" }`, `{ type: "closed" }`,
`{ type: "received", from, fromId, text }`. `JsTimer` (in `glue.rs`)
resolves a `js_sys::Promise` from `setTimeout`; the spawner is
`spawn_local`; `keepalive` is spawned on every `ready`.

- `build:wasm`: `cargo build --manifest-path src-core/Cargo.toml -p
  pastevia-wasm --target wasm32-unknown-unknown --release && wasm-bindgen
  --target web --out-dir src-web-client/pkg
  src-core/target/wasm32-unknown-unknown/release/pastevia_wasm.wasm`.

- [ ] **Step 1: Write the failing headless tests** in `tests/browser.rs`
      (`wasm_bindgen_test_configure!(run_in_browser)`), two `WebSession`s
      with `JsTimer` over an in-memory switch inside the page:
  - `pinned_round_trip_in_the_browser`: Thai multi-line text sent one way
    arrives once and is acked; then the other way.
  - `wrong_pin_is_refused_in_the_browser`: a sender that pins a different
    id gets `"device not trusted"` and the receiver gets no event.
- [ ] **Step 2: Run**, from `src-core`,
      `cargo test -p pastevia-wasm --target wasm32-unknown-unknown --test browser`
      with `CHROMEDRIVER` set to the installed ChromeDriver — Expected:
      FAIL.
- [ ] **Step 3: Implement** `glue.rs` and the scripts. Run `pnpm build:wasm`
      — Expected: `src-web-client/pkg/pastevia_wasm.js` and
      `pastevia_wasm_bg.wasm`; record the gzipped size in the ledger.
- [ ] **Step 4: Run** the headless command, the wasm clippy of
      `pastevia-wasm`, and every Rust gate — Expected: PASS.

### Task 6: Web client page

**Files:**

- Create: `src-web-client/index.html`, `main.tsx`, `App.tsx`, `wasm.ts`
  (the `Client` loader, the only import of `pkg/`), `store.ts`
  (IndexedDB), `lock.ts`, `relay.ts`, `clipboard.ts`, `i18n.ts`,
  `index.css`, and a `*.test.tsx` beside each module with behaviour;
  `vite.web.config.ts`, `tsconfig.web.json`
- Modify: `package.json` (`build:web`, devDependency `fake-indexeddb`),
  `vite.config.ts` (test `include` and coverage `include` gain
  `src-web-client/**`, coverage excludes `src-web-client/main.tsx` and
  `src-web-client/pkg/**`), `tsconfig.json` (no change; the web tsconfig
  is its own)

**Interfaces:**

- Consumes: Task 5's `Client`, `generate_identity`, `identity_device_id`,
  `room_code_hash`.
- `store.ts`: database `pastevia-web`, stores `identity` (one key),
  `pins` (`{ id, name }`), `usedCodes` (hex hashes);
  `forget()` clears `identity` and `pins` only.
- `lock.ts`: `navigator.locks.request("pastevia-identity", { ifAvailable:
  true }, ..)` held for the page's life; no lock means the page shows the
  second-tab message and opens neither the database nor a WebSocket.
- `relay.ts`: `new WebSocket(origin.replace(/^http/, "ws") + "/v1/ws")`,
  `binaryType = "arraybuffer"`; each message goes to `client.receive`;
  `close` calls `client.closed()` and reconnects after 1, 2, 4, 8, 16, then
  every 30 s; a successful `ready` resets the delay.
- `vite.web.config.ts`: `root: "src-web-client"`, `build.outDir:
  "../dist-web"`, `build.assetsInlineLimit: 0`, no `modulePreload`
  polyfill, so the output has no inline script, inline style or `data:`
  URL.
- English strings, exactly: `"Pastevia is open in another tab"`,
  `"Add this id to the relay's allow.txt and restart the relay"`,
  `"The browser did not allow clipboard access. Paste here with Ctrl+V, then press Send"`,
  `"Press Ctrl+C to copy"`, `"Paste from clipboard and send"`, `"Send"`,
  `"Copy"`, `"Pair"`, `"Forget this browser"`, `"Text is over 64 KiB"`,
  `"This pairing code was already used"`, and the risk sentence
  `"Whoever controls the relay's files controls this page and can read what it sends."`
  Thai, exactly: `"Pastevia เปิดอยู่ในแท็บอื่น"`,
  `"เพิ่มรหัสนี้ใน allow.txt ของรีเลย์ แล้วรีสตาร์ตรีเลย์"`,
  `"เบราว์เซอร์ไม่อนุญาตให้อ่านคลิปบอร์ด วางที่นี่ด้วย Ctrl+V แล้วกดส่ง"`,
  `"กด Ctrl+C เพื่อคัดลอก"`, `"วางจากคลิปบอร์ดแล้วส่ง"`, `"ส่ง"`,
  `"คัดลอก"`, `"จับคู่"`, `"ลืมเบราว์เซอร์นี้"`, `"ข้อความเกิน 64 KiB"`,
  `"รหัสจับคู่นี้ถูกใช้ไปแล้ว"`,
  `"ใครคุมไฟล์ของรีเลย์ก็คุมหน้านี้และอ่านสิ่งที่ส่งได้"`. The Task 3 and
  Task 4 labels map to one Thai and one English string each, with an
  unknown label shown as the generic "pairing failed" or "send failed".

- [ ] **Step 1: Write the failing Vitest tests** (jsdom, `fake-indexeddb`,
      a mocked `wasm.ts`, a fake `navigator.locks`, a fake `WebSocket`):
  - `second_tab_is_inert`: no lock, the page shows the second-tab string,
    `indexedDB.open` and `WebSocket` are never called.
  - `first_visit_shows_device_id_and_allow_list_hint`: no stored identity,
    `generate_identity` is called once, its bytes are stored, and the page
    shows the 64-hex id and the allow-list string.
  - `pairing_field_has_c21_attributes`: the field has `autocomplete="off"`,
    `spellcheck="false"`, `autocapitalize="off"`, `autocorrect="off"`, is
    not `type="password"`, and the document has no `form` element.
  - `url_is_ignored`: with `location.hash` and `location.search` holding a
    pairing string, the field is empty and `pair` is never called.
  - `code_hash_is_stored_before_pair`: the hash is in `usedCodes` before
    `pair` is called (the mock reads the store when called).
  - `used_code_is_refused_after_reload`: a second page load with the same
    string shows the already-used string and never calls `pair`.
  - `pairing_failure_stays_until_dismissed`: a rejected `pair` shows the
    mapped string, `pair` was called once, and the string stays until the
    dismiss button is pressed.
  - `paired_device_is_stored_and_session_restarts`: a resolved `pair`
    stores `{ id, name }` in `pins`, closes the WebSocket and opens a new
    one whose `Client` gets the new pin list.
  - `paste_and_send_uses_read_text`: `readText` resolves `"สวัสดี"`, then
    `send_text(chosen id, "สวัสดี")` is called.
  - `clipboard_denial_falls_back_to_the_text_box`: `readText` rejects with
    `NotAllowedError`, and also when `navigator.clipboard` is undefined;
    the text box has focus and the fallback string is shown; `send_text` is
    not called.
  - `copy_uses_write_text`: `writeText` gets the received text.
  - `copy_failure_selects_the_text`: `writeText` rejects; a read-only box
    holds the text, its whole content is selected, and the Ctrl+C string is
    shown.
  - `oversize_text_is_refused`: 65 537 bytes of UTF-8 (for example 21 846
    Thai characters of 3 bytes) shows the over-64-KiB string and
    `send_text` is not called; 65 536 bytes is sent.
  - `received_text_is_not_stored`: after an `onEvent` received item,
    IndexedDB holds only the `identity`, `pins` and `usedCodes` stores, and
    none of their values contains the text; `localStorage` is empty.
  - `forget_keeps_used_codes`: after "Forget this browser", `identity` and
    `pins` are empty and `usedCodes` is unchanged.
  - `reconnect_backs_off`: three closes in a row reconnect after 1 s, 2 s
    and 4 s (fake timers); a `ready` resets to 1 s.
  - `dropped_socket_fails_a_running_pairing`: a close while `pair` is
    pending calls `client.closed()` and shows the cancelled string when the
    promise rejects; no second `pair` call.
  - `devices_screen_states_the_risk`: the risk sentence is shown.
  - `built_page_has_no_inline_code_or_data_urls`: reads `dist-web/index.html`
    (skipped when the build is absent, and run by the gate after
    `pnpm build:web`): no `<script>` without `src`, no `<style>`, no
    `style=` attribute, no `data:`; every referenced file exists in
    `dist-web/`.
- [ ] **Step 2: Run** `pnpm test` — Expected: FAIL for the new tests, the
      156 existing tests pass.
- [ ] **Step 3: Implement** the modules and `App.tsx` after the spec's
      sketch: device selector, "Paste from clipboard and send", text box
      with Send, received list with Copy, devices screen with the risk
      sentence and Forget.
- [ ] **Step 4: Run** `pnpm build:web`, then `pnpm test`, `pnpm lint`,
      `pnpm build` — Expected: PASS, coverage at least 95 % for
      `src-web-client` and `src-app`; `dist-web/` holds `index.html`, the
      script, the stylesheet and the `.wasm`.

## Self-check against the spec

- Covered here: shared routing (Part 1), WASM crate (Part 2), browser
  login (C4), browser pairing (C3-B, C5, C8, C9, C11, C12, C15, C19, C20,
  C21), normal links, web UI, errors and limits, the headless run.
- Left to 30e: desktop "Pair a web browser" UI and IPC, C17, auto sync and
  images skipping `web` peers, the device list showing the kind, the
  relay restart after a desktop pairing, `docs/verification/PV-30.md`,
  ADR 0001 amendment, the README note on the web listener, Edge and the
  manual run with `mkcert`.
