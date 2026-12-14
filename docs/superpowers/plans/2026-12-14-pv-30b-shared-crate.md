# PV-30b Shared Core Crate Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Move the code the browser must run exactly as the apps do out of
`src-core` into a crate that builds both natively and for
`wasm32-unknown-unknown`, with `src-core` re-exporting it so its callers and
tests keep working.

**Architecture:** `src-core` becomes a Cargo workspace root with one member,
`src-core/proto` (package `pastevia-proto`, lib `pastevia_proto`). The crate
holds the identity and fingerprint, the TLS configurations and verifier, the
envelope codec, the generic WebSocket link over any `AsyncRead + AsyncWrite`,
the pairing link and the PV-09 message framing. It has no timers, no sockets
and no files: timeouts, TCP, the peer store and the pairing steps stay in
`src-core`, which wraps the moved functions. Trust in pinned devices reaches
the crate through a `PinSet` trait that `src-core`'s `Peers` implements.

**Tech Stack:** Rust 2024, rustls 0.23 (ring), tokio-rustls 0.26,
tokio-tungstenite 0.30 (`handshake` only), tokio (`io-util` only), rcgen 0.14,
serde, uuid, base64.

**Spec:** `docs/superpowers/specs/2026-12-14-pv-30-web-client-design.md`
(Constraints; Design, Parts 1; Tests, "Shared crate"; Builder's calls).

This is plan 2 of 5 for PV-30: 30a relay (done, `c96586e`), 30b shared crate,
30c room pairing in Rust, 30d WASM and web client, 30e desktop UI and
verification.

## Global Constraints

- AGENTS.md: no comments in code or config files, `#[allow(...)]` and other
  tool directives excepted; tests explain intent.
- `src-core` "may change shape for the shared crate (traits for timers or
  I/O, moved modules) as long as every existing test, the PV-27 relay tests
  included, passes unchanged. A test that must change is reported with the
  reason."
- No security logic is copied: each moved item exists once, in
  `pastevia-proto`, and `src-core` uses it through `pub use`.
- The crate builds for `wasm32-unknown-unknown`. The spike found this needs
  clang (`C:\Program Files\LLVM\bin\clang.exe`, 23.1.7 on this machine), the
  `web` feature of `rustls-pki-types`, and getrandom 0.2, 0.3 and 0.4 with
  their `js`/`wasm_js` backends.
- Timers: the crate has none. Builder's call taken here: every timeout stays
  in `src-core` around the crate's untimed futures; 30d adds its own browser
  timer around the same futures.
- Gates, run from `src-core` exactly as AGENTS.md writes them: `cargo fmt
  --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`,
  `cargo cov` (at least 95 % lines). They must cover both crates without new
  flags, so the workspace sets `default-members`.
- Baseline before Task 1: `cargo test` reports `496 passed; 0 failed; 14
  ignored` (pre-commit run of `c96586e`). After every task the passed counts
  of both crates add up to 496 plus the tests this plan adds, and 14 stay
  ignored. A lower sum means a test was lost in a move.
- Windows is the only platform run.

## Review Focus

1. A revoked device keeps its open link: `WsLink` must ask the same shared
   `Peers` state after the move, not a copy taken at dial time. Pinned by the
   existing `revoke_makes_open_link_untrusted`,
   `revoke_refuses_next_received_envelope` and `revoke_applies_over_relay`,
   which stay in `src-core` and must run in Task 4.
2. A silent peer hangs a dial or accept forever because the timeout moved
   away with the code. Pinned by `dial_times_out_on_silent_server`,
   `silent_stream_times_out` and `silent_peer_times_out`, which must run in
   Tasks 4 and 5.
3. The wire format changes in the move (field order, base64, a renamed
   serde tag), so a new app cannot talk to an old one. Pinned by
   `envelope_bytes_unchanged` and `pairing_frame_bytes_unchanged`, written
   before the move in Tasks 2 and 5.
4. A `print!` or `dbg!` slips into product code under `proto/src`, which the
   existing no-print scan does not read. Task 1 extends the scan.
5. Something in the crate pulls a runtime timer or socket that only fails
   in the browser. Task 6 refuses `mio` in the wasm dependency tree, and the
   wasm build is a gate.

---

## File Structure

```text
src-core/Cargo.toml                 workspace root: [workspace], default-members, pastevia-proto path dependency
src-core/proto/Cargo.toml           the shared crate's manifest, native and wasm32 dependencies
src-core/proto/src/lib.rs           module declarations and re-exports only
src-core/proto/src/ids.rs           is_device_id, valid_name, StoreError
src-core/proto/src/mime.rs          Mime, MAX_IMAGE_BYTES
src-core/proto/src/protocol.rs      moved from src-core/src/protocol.rs, without chunks
src-core/proto/src/tls.rs           moved from src-core/src/transport/tls.rs, plus PinSet
src-core/proto/src/link.rs          TransportError, Link, WsLink<S>, client, server, PairingLink<S>
src-core/proto/src/pairing.rs       PairError, Msg, read_msg, write_msg, checked, MAX_PAIR_FRAME
src-core/src/protocol.rs            pub use of the crate's protocol, plus chunks and its tests
src-core/src/transport/tls.rs       deleted; transport re-exports the crate's tls
src-core/src/transport/ws.rs        TCP, Listener, timeouts and the wrappers dial_stream/accept_stream
```

A module's `#[cfg(test)] mod tests` moves with the module when its tests
reach private items of the moved code. Tests that use only public items, or
that need `Peers`, TCP, `Config` or tokio's runtime, stay in `src-core` and
run against the re-exports. Each moved test is listed in the task's ledger
line with the edits it needed (imports only, or the reason for more).

---

### Task 1: Workspace and the crate's first items

**Files:**

- Modify: `src-core/Cargo.toml`, `src-core/Cargo.lock`
- Create: `src-core/proto/Cargo.toml`, `src-core/proto/src/lib.rs`,
  `src-core/proto/src/ids.rs`, `src-core/proto/src/mime.rs`
- Modify: `src-core/src/discovery.rs` (`is_device_id`),
  `src-core/src/transport/peers.rs` (`valid_name`),
  `src-core/src/keystore.rs` (`StoreError` and its `Display`/`Error`),
  `src-core/src/picture.rs` (`Mime`, `MAX_IMAGE_BYTES`),
  `src-core/src/lib.rs` (`no_print_tests`)

**Interfaces:**

- Produces, in `pastevia_proto`:
  `pub fn is_device_id(s: &str) -> bool`,
  `pub fn valid_name(name: &str) -> bool`,
  `pub enum StoreError { Io, Corrupt }` with the same `Display` strings,
  `pub enum Mime` with `parse(&str) -> Option<Mime>`,
  `as_str(self) -> &'static str`, `pub fn magic(self) -> &'static [u8]` and
  its `Serialize`, `pub const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024`.
- `src-core` keeps every old path: `discovery::is_device_id`,
  `keystore::StoreError`, `picture::{Mime, MAX_IMAGE_BYTES}` are `pub use`;
  `peers.rs` uses `pastevia_proto::valid_name`.
- `Mime::format` uses `image::ImageFormat`, so it becomes a private
  `fn image_format(mime: Mime) -> ImageFormat` in `picture.rs`.
  `MAX_PIXELS` stays in `picture.rs`.

- [ ] **Step 1: Record the baseline**

Run (from `src-core`): `cargo test 2>&1 | grep "test result"`
Expected: `496 passed; 0 failed; 14 ignored` on the lib line. Write it to
the ledger.

- [ ] **Step 2: Make `src-core` a workspace**

In `src-core/Cargo.toml` add `[workspace]` with `members = ["proto"]`,
`default-members = [".", "proto"]` and `exclude = ["plugins"]`, and add
`pastevia-proto = { path = "proto" }` to `[dependencies]`. The proto
manifest has `name = "pastevia-proto"`, `edition = "2024"`,
`[lib] name = "pastevia_proto"` and, for now, `serde` with `derive`.

- [ ] **Step 3: Extend the no-print scan, and watch it fail**

In `no_print_tests::product_code_has_no_print_macros` scan
`concat!(env!("CARGO_MANIFEST_DIR"), "/proto/src")` as well. Put a
`println!("x")` in `proto/src/ids.rs`.
Run: `cargo test product_code_has_no_print_macros`
Expected: FAIL naming `proto/src/ids.rs`. Remove the line.

- [ ] **Step 4: Move the items**

Move the four items with their impls, unchanged, into `ids.rs` and
`mime.rs`; leave `pub use` lines in their old modules. Their tests stay
where they are.

- [ ] **Step 5: Run the gates**

Run: `cargo test 2>&1 | grep "test result"`
Expected: the two non-empty result lines add up to 496 passed, 14 ignored.
Run: `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check`
Expected: clean.
Run: `cargo cov 2>&1 | grep -E "proto.src|TOTAL"`
Expected: rows for `proto\src\ids.rs` and `proto\src\mime.rs` appear (the
plain gate command covers the member), TOTAL at least 95 %.

---

### Task 2: Envelope codec

**Files:**

- Move: `src-core/src/protocol.rs` to `src-core/proto/src/protocol.rs`
- Create: `src-core/src/protocol.rs` (re-export, `chunks`, picture tests)
- Modify: `src-core/proto/Cargo.toml` (`serde_json`, `uuid` with `v4` and
  `serde`, `base64`)

**Interfaces:**

- Consumes: `is_device_id`, `Mime`, `MAX_IMAGE_BYTES` (Task 1).
- Produces, in `pastevia_proto::protocol`: everything `protocol.rs` has
  today except `chunks`: `VERSION`, `MAX_TEXT_BYTES`, `MAX_FRAME`,
  `CHUNK_BYTES`, `Envelope`, `Body`, `Reason`, `Rejection`, `encode`,
  `decode`, `Envelope::ack`, `Rejection::reply`.
- `src-core::protocol` is `pub use pastevia_proto::protocol::*;` plus
  `pub fn chunks(own_id: &str, first_sequence: u64, transfer_id: Uuid,
  picture: &Picture) -> Vec<Envelope>`, unchanged.

- [ ] **Step 1: Pin the wire format before the move**

Add to the tests of today's `src-core/src/protocol.rs`:

```rust
#[test]
fn envelope_bytes_unchanged() {
    let e = Envelope {
        message_id: Uuid::from_u128(1),
        origin_device_id: "0123456789abcdef0123456789abcdef".to_owned(),
        sequence: 7,
        body: Body::ClipboardSync { text: "สวัสดี\nhi".to_owned() },
    };
    assert_eq!(String::from_utf8(encode(&e)).unwrap(), EXPECTED);
}
```

`EXPECTED` is a `const &str` holding the exact output of today's `encode`
for that envelope: run once with a placeholder, copy the bytes from the
failure, and check by eye that they hold the text, the id and the sequence.
Add a second envelope with `Body::ClipboardChunk` (mime `image/png`, size 3,
data `[1, 2, 3]`) to the same test.
Run: `cargo test envelope_bytes_unchanged`
Expected: PASS on today's code.

- [ ] **Step 2: Move the codec**

`git mv` the file into `proto/src/`, then create the new
`src-core/src/protocol.rs` with the re-export, `chunks`, and the tests that
need `Picture` (the second `mod` at today's line 643). The test from Step 1
moves with the codec.

- [ ] **Step 3: Run the gates**

Run: `cargo test envelope_bytes_unchanged` and the Task 1 Step 5 commands.
Expected: PASS, sum 497 passed (496 plus Step 1), 14 ignored, clippy and
fmt clean, cov at least 95 %.

---

### Task 3: TLS identity, configurations and verifier

**Files:**

- Move: `src-core/src/transport/tls.rs` to `src-core/proto/src/tls.rs`
- Modify: `src-core/src/transport.rs`, `src-core/src/transport/peers.rs`,
  `src-core/src/transport/ws.rs`, `src-core/src/transport/relay.rs`,
  `src-core/proto/Cargo.toml` (`rustls` with `ring` and `std`, `rcgen` with
  `ring`, `ring`)

**Interfaces:**

- Consumes: `StoreError` (Task 1).
- Produces, in `pastevia_proto::tls`:
  `pub trait PinSet: Send + Sync + 'static { fn contains(&self, fp: &Fingerprint) -> bool; }`,
  `pub type Pins = Arc<dyn PinSet>`,
  `pub enum Trust { Pinned(Pins), Pairing, Exact(Fingerprint) }`,
  `Tls { pub peers: Option<Pins>, .. }` and
  `pub fn pinned(identity: &Identity, peers: impl PinSet) -> Self`,
  plus `Identity`, `Fingerprint`, `SERVER_NAME`, `Tls::new`, `client`,
  `server`, `relay_client`, `peer_fingerprint`, `Verifier`. Items that were
  `pub(crate)` become `pub`; nothing else changes.
- `src-core`: `impl PinSet for Peers` delegating to `Peers::contains`;
  `transport` re-exports `pastevia_proto::tls::*` under the old paths
  (`transport::tls::...` and the names `transport` re-exports today).

- [ ] **Step 1: Write the failing pin-set test**

In `src-core/src/transport/peers.rs` tests:

```rust
#[test]
fn peers_are_a_shared_pin_set() {
    let a = Identity::generate().fingerprint();
    let peers = pins(&[a]);
    let set: Pins = Arc::new(peers.clone());
    assert!(set.contains(&a));
    peers.revoke(&a).unwrap();
    assert!(!set.contains(&a));
}
```

Run: `cargo test peers_are_a_shared_pin_set`
Expected: FAIL to compile, `PinSet`/`Pins` not found.

- [ ] **Step 2: Move the module and add `PinSet`**

`git mv` the file. Its tests move with it, since they reach `Verifier`
internals; in the crate they use a test-only `pins(fps: &[Fingerprint]) ->
Pins` over a `Vec<Fingerprint>`, and `crate::is_device_id`. In `src-core`,
`Trust::Pinned(x)` becomes `Trust::Pinned(Arc::new(x))` where `x` is a
`Peers`; report each test line this touches.

- [ ] **Step 3: Run the gates**

Run: `cargo test peers_are_a_shared_pin_set`, then the Task 1 Step 5
commands.
Expected: PASS, sum 498 passed, 14 ignored, clean, cov at least 95 %.

---

### Task 4: Generic link and pairing link

**Files:**

- Create: `src-core/proto/src/link.rs`
- Modify: `src-core/src/transport.rs` (`TransportError`, `Link` move out),
  `src-core/src/transport/ws.rs`, `src-core/proto/Cargo.toml` (`tokio` with
  `default-features = false, features = ["io-util"]`, `tokio-rustls` with
  `default-features = false, features = ["ring"]`, `tokio-tungstenite` with
  `default-features = false, features = ["handshake"]`, `futures-util` with
  `default-features = false, features = ["sink", "std"]`)

**Interfaces:**

- Consumes: `Tls`, `Pins`, `Fingerprint`, `SERVER_NAME`,
  `peer_fingerprint` (Task 3); `Envelope`, `encode`, `decode`, `MAX_FRAME`,
  `Reason` (Task 2).
- Produces, in `pastevia_proto::link`:
  `pub enum TransportError` (same variants and `Display`),
  `#[allow(async_fn_in_trait)] pub trait Link` (same methods),
  `pub struct WsLink<S>` with `peer_fingerprint()` and `impl Link`,
  `pub async fn client<S: AsyncRead + AsyncWrite + Unpin>(io: S, own_id: &str, tls: &Tls) -> Result<WsLink<S>, TransportError>`
  (TLS client then WebSocket client, no timeout),
  `pub async fn server<S: AsyncRead + AsyncWrite + Unpin>(io: S, own_id: &str, tls: &Tls) -> Result<WsLink<S>, TransportError>`
  (TLS accept then WebSocket accept, no timeout),
  `pub fn io_err(io: std::io::Error) -> TransportError`,
  `pub struct PairingLink<S> { pub stream: TlsStream<S>, .. }` with
  `pub fn new(stream: TlsStream<S>) -> Result<Self, TransportError>`,
  `channel_binding() -> [u8; 32]` and `peer_fingerprint() -> Fingerprint`.
- `src-core` keeps: `pub type WsLink<S = TcpStream> =
  pastevia_proto::link::WsLink<S>;`, the same for `PairingLink`;
  `dial_stream` and `accept_stream` with their signatures, now
  `timeout(cfg.connect_timeout, pastevia_proto::link::client(io, own_id, tls))`
  and the same with `server`, mapping the elapsed timeout to
  `TransportError::Timeout`; `dial`, `tls_connect`, `Listener`,
  `PairingListener` and `dial_pairing` unchanged in `src-core`.

- [ ] **Step 1: Confirm the guard tests exist and pass before the move**

Run: `cargo test revoke_ ; cargo test silent ; cargo test times_out`
Expected: `revoke_makes_open_link_untrusted`,
`revoke_refuses_next_received_envelope`, `revoke_applies_over_relay`,
`dial_times_out_on_silent_server` and `silent_stream_times_out` each PASS.
Write the list to the ledger.

- [ ] **Step 2: Move the code**

Move the generic half of `ws.rs` (`ws_config`, `untrusted`, `io_err`,
`map_err`, `WsLink`, `tls_client`, `ws_client`, `ws_server`, `PairingLink`,
`PAIR_LABEL`) and the `Link`/`TransportError` definitions. Tests in `ws.rs`
use TCP, `Peers` and `Config`, so they stay in `src-core`.

- [ ] **Step 3: Run the gates**

Run: the Step 1 commands, then the Task 1 Step 5 commands.
Expected: the same five tests PASS, sum 498 passed, 14 ignored, clean, cov
at least 95 %.

---

### Task 5: PV-09 message framing

**Files:**

- Create: `src-core/proto/src/pairing.rs`
- Modify: `src-core/src/transport/pairing.rs`, `src-core/proto/Cargo.toml`
  (`ring` already present)

**Interfaces:**

- Consumes: `TransportError` (Task 4), `valid_name` (Task 1).
- Produces, in `pastevia_proto::pairing`:
  `pub enum PairError` (same variants and `Display`),
  `pub enum Msg` (same variants and serde attributes),
  `pub const MAX_PAIR_FRAME: usize = 1024`,
  `pub async fn write_msg<S: AsyncWrite + Unpin>(s: &mut S, m: &Msg) -> Result<(), PairError>`,
  `pub async fn read_msg<S: AsyncRead + Unpin>(s: &mut S) -> Result<Msg, PairError>`,
  `pub fn checked(name: String) -> Result<String, PairError>`.
- `src-core::transport::pairing` keeps `Code`, `QrSecret`, `Confirm`, the
  proofs, `wait`, `connect`, `wait_qr`, `connect_qr` and every timer, and
  re-exports `PairError`.

- [ ] **Step 1: Pin the frame bytes before the move**

Add to today's `transport/pairing.rs` tests:

```rust
#[tokio::test]
async fn pairing_frame_bytes_unchanged() {
    let mut out = Vec::new();
    write_msg(&mut out, &Msg::Ready { name: "บ้าน".to_owned() }).await.unwrap();
    write_msg(&mut out, &Msg::Confirm { accepted: true }).await.unwrap();
    assert_eq!(out, EXPECTED);
}
```

`EXPECTED` is a `const &[u8]` captured from today's code as in Task 2
Step 1, then checked by eye: each frame is a 2-byte big-endian length and a
JSON object with `"type"` in camelCase.
Run: `cargo test pairing_frame_bytes_unchanged`
Expected: PASS on today's code.

- [ ] **Step 2: Move the framing**

Move the listed items; the Step 1 test moves with them. The rest of
`pairing.rs`, its tests included, stays and imports from the crate.

- [ ] **Step 3: Run the gates**

Run: `cargo test pairing_frame_bytes_unchanged ; cargo test
silent_peer_times_out`, then the Task 1 Step 5 commands.
Expected: both PASS, sum 499 passed, 14 ignored, clean, cov at least 95 %.

---

### Task 6: wasm32 build

**Files:**

- Modify: `src-core/proto/Cargo.toml` (wasm32-only dependencies),
  `src-core/.cargo/config.toml` (wasm32 target section)
- Modify: `AGENTS.md` (gate list)

**Interfaces:**

- Produces: `pastevia-proto` builds for `wasm32-unknown-unknown`; 30d links
  against it.

- [ ] **Step 1: Watch the wasm build fail**

Run: `cargo build -p pastevia-proto --target wasm32-unknown-unknown`
Expected: FAIL (ring needs a C compiler for wasm32, or getrandom refuses
the target).

- [ ] **Step 2: Add the wasm32 settings**

Under `[target.'cfg(target_arch = "wasm32")'.dependencies]` in the proto
manifest: `rustls-pki-types` with `web`; getrandom 0.2 with `js`; getrandom
0.3 and 0.4 with `wasm_js` (renamed keys, for example `getrandom_02`, since
one manifest names three versions). In `.cargo/config.toml` add
`[target.wasm32-unknown-unknown]` with the rustflags getrandom needs and
`[env]` `CC_wasm32_unknown_unknown` pointing at the clang above. Each
setting the build turns out not to need is left out; each one added beyond
this list is a ledger ruling.

- [ ] **Step 3: Build and check the tree**

Run: `cargo build -p pastevia-proto --target wasm32-unknown-unknown`
Expected: `Finished`.
Run: `cargo clippy -p pastevia-proto --target wasm32-unknown-unknown -- -D warnings`
Expected: clean.
Run: `cargo tree -p pastevia-proto --target wasm32-unknown-unknown -e normal -i mio`
Expected: an error saying `mio` is not in the tree (no tokio sockets or
timers reach the browser).

- [ ] **Step 4: Record the gate**

Add the two wasm commands of Step 3 to the gate list in `AGENTS.md`, under
`cd src-core`. Run `pnpm lint`.
Expected: clean.

- [ ] **Step 5: Run every gate**

Run, from `src-core`: `cargo fmt --check`, `cargo clippy --all-targets --
-D warnings`, `cargo test`, `cargo cov`, and the Step 3 commands; from the
repository root: `pnpm lint`, `pnpm test`.
Expected: all clean; Rust sum 499 passed, 14 ignored; cov at least 95 %;
`pnpm test` unchanged at 156 passed.
