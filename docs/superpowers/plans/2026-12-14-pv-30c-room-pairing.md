# PV-30c Room Pairing in Rust Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let a desktop pair with a stranger device through a relay room:
the desktop opens a room on its normal relay session, accepts exactly one
pairing-mode TLS link from the room peer, and runs the room responder
(C22) with both HMAC proofs, pending pins and a 2-minute deadline.

**Architecture:** Everything the browser must run the same way goes into
`pastevia-proto` (`proto/src/room.rs`): the pairing string, the two proofs
and the untimed room exchange over a `PairingLink<S>`. `src-core` adds the
room frames to its relay client, a room handle on `RelayLinks` that keeps
room-peer frames away from the pinned accept path, pending pins and a
`kind` on `Peer`, and the timed desktop responder in
`src/transport/room.rs`. The UI, the IPC command and the C17 lock-out of
LAN and QR arming come in 30e; the browser side in 30d.

**Tech Stack:** Rust 2024, ring 0.17 (HMAC, SystemRandom), rustls 0.23,
tokio-rustls 0.26, tokio, serde.

**Spec:** `docs/superpowers/specs/2026-12-14-pv-30-web-client-design.md`
(Rooms; Pairing through the relay, C5, C8, C9, C12, C13, C15, C17, C22 to
C24, Desktop (responder); Normal links, `Peer.kind`; Tests, "Desktop",
"Proofs", "Pairing string").

This is plan 3 of 5 for PV-30: 30a relay (done, `c96586e`), 30b shared
crate (done, not yet committed), 30c room pairing in Rust, 30d WASM and web
client, 30e desktop UI and verification.

## Global Constraints

- AGENTS.md: no comments in code or config files, tool directives such as
  `#[allow(...)]` excepted; names and tests explain intent.
- No security logic is copied: the pairing string, the proofs and the room
  exchange exist once, in `pastevia-proto`; `src-core` and 30d call them.
- `pastevia-proto` keeps no timers and no sockets, and still builds for
  `wasm32-unknown-unknown` (the two wasm gates in AGENTS.md, run from
  `src-core`).
- Relay wire, as the Go relay of 30a speaks it: `ROOM_OPEN` = kind 7 + 8
  ASCII code bytes, `ROOM_JOIN` = kind 8 + 8 bytes, `ROOM_PEER` = kind 9 +
  32-byte id, `ROOM_ERROR` = kind 10 + 1 reason byte (1 unknown, 2 taken,
  3 expired). Code alphabet `0123456789ABCDEFGHJKMNPQRSTVWXYZ`. HELLO with
  no ids is valid.
- Proof inputs (C24), exactly:
  `HMAC-SHA256(key = the 10 bytes s decodes to, label || B || fp_I || fp_R || R)`,
  labels `pastevia-pair-relay-v1-I` and `pastevia-pair-relay-v1-R`, `B` the
  32-byte `PairingLink::channel_binding()` (label
  `EXPORTER-pastevia-pair-v1`, no context), `fp_*` the raw 32-byte
  `Fingerprint`, `R` the 8 upper-case ASCII bytes. Proof checks are
  constant time (`ring::hmac::verify`).
- Roles are fixed (C15): the desktop is always the responder.
- Deadline (C23): 2 minutes from the start of `pair_web`, covering
  `ROOM_PEER`, the accept and the whole exchange. Constant
  `ROOM_DEADLINE = Duration::from_secs(120)` in `pastevia-proto` (a
  `Duration` is not a timer).
- Existing tests keep passing. A test that must change is reported with the
  reason; adding the new `kind` field to the `Peer { .. }` literals in
  existing tests is such a change and is reported as one list.
- Gates, from `src-core`: `cargo fmt --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo cov`
  (at least 95 % lines), the two wasm commands; from the root `pnpm lint`.
  Baseline: `cargo test` 474 + 26 = 500 passed, 14 ignored.
- Windows is the only platform run.

## Review Focus

1. A relay sends `hello` (or `nonce`, `reveal`, garbage) instead of
   `proof_I` and the desktop falls into the PV-09 code path (the broken
   P1). Task 2 `responder_refuses_anything_but_a_proof_first` and Task 6
   `room_responder_ends_on_hello_without_sending`.
2. A room-peer link reaches `on_accept` (the pinned path), or a second link
   from the room peer is taken. Task 5 `room_peer_never_reaches_on_accept`
   and `second_room_link_fails_the_room`.
3. A pending pin is trusted early: the verifier, HELLO or `route` accepts
   it before both confirms. Task 3 `pending_pin_is_invisible` and Task 5
   `route_drops_pending_peer`.
4. The desktop waits forever because the relay keeps the room open and
   says nothing. Task 6 `room_responder_fails_at_deadline`.
5. A peers file written by this version fails to load in the previous
   app version (`deny_unknown_fields` meets `kind`). Accepted: there is no
   downgrade path today; recorded here so the reviewer weighs it. Reading
   an old file without `kind` is pinned by Task 3
   `peer_without_kind_reads_as_app`.

---

### Task 1: Pairing string and proofs

**Files:**

- Create: `src-core/proto/src/room.rs`
- Modify: `src-core/proto/src/lib.rs` (`pub mod room;`),
  `src-core/proto/src/pairing.rs` (`PairError::Room`)

**Interfaces:**

- Produces, in `pastevia_proto::room`:

```text
pub const ROOM_DEADLINE: Duration;               // 120 s
pub struct RoomCode([u8; 8]);                    // canonical upper-case ASCII
impl RoomCode { pub fn as_bytes(&self) -> &[u8; 8]; pub fn as_str(&self) -> &str; }
pub struct RoomSecret([u8; 10]);                 // no Clone, Debug prints "RoomSecret(..)"
pub fn draw() -> Result<(RoomCode, RoomSecret), PairError>;  // two separate SystemRandom fills: 5 bytes, 10 bytes
pub fn pairing_string(code: &RoomCode, secret: &RoomSecret) -> String;  // RRRR-RRRR-SSSS-SSSS-SSSS-SSSS
pub fn parse_pairing_string(input: &str) -> Option<(RoomCode, RoomSecret)>;
pub enum Side { Initiator, Responder }
pub fn room_proof(side: Side, secret: &RoomSecret, binding: &[u8; 32],
                  fp_i: &Fingerprint, fp_r: &Fingerprint, code: &RoomCode) -> [u8; 32];
pub fn room_proof_ok(side: Side, secret: &RoomSecret, binding: &[u8; 32],
                     fp_i: &Fingerprint, fp_r: &Fingerprint, code: &RoomCode,
                     mac: &[u8; 32]) -> bool;
pub enum RoomReason { Unknown, Taken, Expired, Other, Ended, SecondLink }
```

- `PairError` gains `Room(RoomReason)`, Display `"pairing room failed"`.
- Crockford encoding: big-endian bit order, 5 bits per character, alphabet
  above. 5 bytes give the 8-character code, 10 bytes the 16-character
  secret.

- [ ] **Step 1: Write the failing tests** in `room.rs`

```text
#[test]
fn proofs_match_fixed_vectors() {
    let secret = RoomSecret((1..=10).collect::<Vec<u8>>().try_into().unwrap());
    let (b, fi, fr) = ([0x11; 32], Fingerprint([0x22; 32]), Fingerprint([0x33; 32]));
    let code = RoomCode(*b"0123ABCZ");
    assert_eq!(hex(&room_proof(Side::Initiator, &secret, &b, &fi, &fr, &code)),
        "5a81c5c74f2c7f92c5e1b3437cecf176f41ad73cc2e70148709357a0df62f584");
    assert_eq!(hex(&room_proof(Side::Responder, &secret, &b, &fi, &fr, &code)),
        "aa488298c500caae3472dc3dee0eb513ce6a0709138801a1e3a14a9a58f34e59");
}
```

These vectors were computed with Python's `hmac` outside this code base.
Further tests, each its own `#[test]`:

- `reflected_initiator_proof_is_refused_as_responder`: `room_proof_ok(Responder, .., proof_I)` is false.
- `proof_over_other_inputs_is_refused`: changing `B`, `fp_I`, `fp_R`, the
  code or the secret by one byte each makes `room_proof_ok` false.
- `pairing_string_round_trips_and_encodes_known_bytes`: the secret
  `01..0a` shows as `041061050R3GG28A`; `RoomCode` drawn from bytes
  `00 44 32 14 ff` is `0123457Z`; `parse_pairing_string(pairing_string(..))`
  gives back the same code and secret bytes.
- `pairing_string_decodes_canonically`: lower case, `I`/`L` as `1`, `O`
  as `0`, hyphens and spaces anywhere are accepted and give the same bytes.
- `pairing_string_refuses_bad_input`: 23 or 25 characters, a `U`, a `*`,
  an empty string each give `None`.
- `draw_gives_separate_code_and_secret`: two draws differ in both parts;
  the code is 8 alphabet characters.
- `secret_debug_hides_bytes`: `format!("{secret:?}") == "RoomSecret(..)"`.

- [ ] **Step 2: Run** `cargo test -p pastevia-proto room` — Expected: FAIL
      (module missing).
- [ ] **Step 3: Implement** the items above. The HMAC key is the 10 decoded
      bytes, never the text. `parse_pairing_string` maps after
      upper-casing, drops `-` and ASCII spaces, then needs exactly 24
      alphabet characters: the first 8 are the code, the last 16 decode to
      the secret.
- [ ] **Step 4: Run** `cargo test -p pastevia-proto room` — Expected: PASS.
      Then the wasm build gate — Expected: `Finished`.

### Task 2: Room exchange in the shared crate

**Files:**

- Modify: `src-core/proto/src/room.rs`, `src-core/proto/src/pairing.rs`
  (`Msg::RoomProof`)

**Interfaces:**

- Consumes: Task 1; `PairingLink<S>` (`stream`, `channel_binding()`,
  `peer_fingerprint()`), `read_msg`, `write_msg`, `checked`.
- Produces:

```text
Msg::RoomProof { mac: [u8; 32] }                 // serde tag "roomProof"
pub struct RoomArming { pub own: Fingerprint, pub peer: Fingerprint,
                        pub code: RoomCode, pub secret: RoomSecret }
pub async fn initiate_room<S: AsyncRead + AsyncWrite + Unpin>(
    link: &mut PairingLink<S>, arming: RoomArming, name: &str) -> Result<String, PairError>;
pub async fn respond_room<S: AsyncRead + AsyncWrite + Unpin>(
    link: &mut PairingLink<S>, arming: RoomArming, name: &str) -> Result<String, PairError>;
pub async fn confirm_room<S: AsyncRead + AsyncWrite + Unpin>(
    link: &mut PairingLink<S>) -> Result<(), PairError>;
```

- Order on the wire: initiator `RoomProof(proof_I)`; responder checks,
  then `RoomProof(proof_R)`; initiator checks, then `Ready { name }`;
  responder `Ready { name }`. Both return the checked peer name. Then the
  caller stores a pending pin and calls `confirm_room`, which writes
  `Confirm { accepted: true }` and needs the peer's `Confirm { accepted:
  true }`, else `Rejected`.
- Both start with C8: `link.peer_fingerprint() != arming.peer` gives
  `Mismatch` before any byte. The responder's first message must be
  `RoomProof`; anything else, or a bad proof, gives `Protocol` with no byte
  written (C22). `arming` is moved in, so `s` is dropped when the function
  returns, whatever the result.

- [ ] **Step 1: Write the failing tests** in `room.rs`, over two
      `PairingLink`s joined by a `tokio::io::duplex` with pairing-mode TLS
      (`Tls::new(.., Trust::Pairing)`, client and server):
  - `room_exchange_trades_names`: both sides return the other's name;
    `confirm_room` succeeds on both.
  - `responder_refuses_anything_but_a_proof_first`: for a first message of
    `Hello`, `Nonce`, `Reveal`, `Proof` (the QR message) and 5 garbage
    bytes, `respond_room` returns `Protocol`, and the initiator side reads
    end of stream, never a message.
  - `wrong_secret_ends_without_reply`: an initiator with another secret
    gets end of stream; the responder returns `Protocol` and wrote nothing.
  - `bad_responder_proof_fails_initiator`: a responder test double that
    answers with `proof_I` reflected makes `initiate_room` return
    `Protocol` and send no `Ready`.
  - `certificate_other_than_room_peer_is_mismatch`: `arming.peer` set to a
    third fingerprint gives `Mismatch` on either side, nothing written.
  - `refused_confirm_is_rejected`: a peer that sends
    `Confirm { accepted: false }` makes `confirm_room` return `Rejected`.
  - `room_proof_frame_bytes`: `write_msg` of `RoomProof { mac: [7; 32] }`
    gives the u16 length prefix and
    `{"type":"roomProof","mac":[7,7,...]}` (32 sevens).
- [ ] **Step 2: Run** `cargo test -p pastevia-proto room` — Expected: FAIL.
- [ ] **Step 3: Implement** the three functions and `Msg::RoomProof`.
- [ ] **Step 4: Run** `cargo test -p pastevia-proto` and
      `pairing_frame_bytes_unchanged` — Expected: PASS, existing pairing
      bytes unchanged.

### Task 3: Peer kind and pending pins

**Files:**

- Modify: `src-core/src/transport/peers.rs`, `src-core/src/transport.rs`
  (export `Kind`), every `Peer { .. }` literal in `src-core/src` (add
  `kind: Kind::App`)

**Interfaces:**

- Produces:

```text
pub enum Kind { App, Web }                       // serde "app" / "web", Default App
pub struct Peer { pub fingerprint, pub name, #[serde(default)] pub kind: Kind }
impl Peers {
    pub fn add_pending(&self, peer: Peer) -> Result<(), PeersError>;   // Invalid on bad name
    pub fn promote(&self, fp: &Fingerprint) -> Result<(), PeersError>;
    pub fn drop_pending(&self, fp: &Fingerprint);
}
```

- Pending pins live only in memory, in a second list beside the trusted
  one; `contains`, `list` and the `PinSet` impl read only the trusted list.
  A fresh `Peers::load` therefore has no pending pins (removed at start).
- `promote` moves the pending entry into the trusted list with the existing
  atomic write. If the id is already trusted, the trusted entry stays as it
  is and the pending one is dropped (C13: never overwrite or downgrade).
  No pending entry for the id gives `Invalid`. A failed write gives `Io`
  and leaves the trusted list unchanged.

- [ ] **Step 1: Write the failing tests** in `peers.rs`:
  - `peer_without_kind_reads_as_app`: a file `[{"fingerprint":..,"name":"a"}]`
    loads with `Kind::App`; a `"kind":"web"` entry loads as `Web`.
  - `pending_pin_is_invisible`: after `add_pending`, `contains` is false,
    `list` lacks it, `Tls::pinned(.., peers)` refuses its certificate
    (`Verifier::verify_client_cert` is an error).
  - `promote_makes_pending_trusted_and_persists`: after `promote`,
    `contains` is true and a reload from the same path lists it with
    `Kind::Web`.
  - `promote_keeps_existing_trusted_pin`: trusted `{name "old", App}`, then
    pending `{name "new", Web}` for the same id and `promote`: the list
    still holds `old`, `App`.
  - `fresh_load_has_no_pending`: pending added, `Peers::load` of the same
    path, `promote` gives `Invalid`.
  - `drop_pending_forgets_it`: `promote` after `drop_pending` gives
    `Invalid`.
- [ ] **Step 2: Run** `cargo test peers` — Expected: FAIL to compile.
- [ ] **Step 3: Implement**; add `kind: Kind::App` to each existing
      `Peer { .. }` literal (record the list of files in the ledger).
- [ ] **Step 4: Run** `cargo test` — Expected: 500 + Tasks 1 to 3 tests
      passed, 14 ignored.

### Task 4: Relay room frames and peerless sessions

**Files:**

- Modify: `src-core/src/transport/relay.rs`

**Interfaces:**

- Produces: `Frame::RoomOpen([u8; 8])`, `Frame::RoomJoin([u8; 8])`,
  `Frame::RoomPeer([u8; 32])`, `Frame::RoomError(u8)` with the kinds of the
  Global Constraints; `read_frame` accepts `HELLO` with zero ids and the
  four room frames with exactly those body lengths; `run_relay` connects
  whenever a relay is set, even with no peers (HELLO with no ids).
  `Session.out` carries `Frame` instead of `(peer, payload)`, so a room
  frame can be written on the session; `pump` sends `Frame::Send`.

- [ ] **Step 1: Write the failing tests**:
  - add the four frames to `all_frames()`, so `frames_round_trip` covers
    them;
  - `empty_hello_is_valid`: `read_raw(&raw(1, &[]))` is `Hello(vec![])`;
  - extend `malformed_bodies_are_rejected` with room bodies of 7 and 9
    code bytes, 31 and 33 id bytes, 0 and 2 reason bytes;
  - `relay_session_starts_without_peers`: `run_relay` with an empty
    `Peers` and a `FakeRelay` set: the relay accepts a connection whose
    first frame is `Hello(vec![])`.
- [ ] **Step 2: Run** `cargo test relay` — Expected: FAIL.
- [ ] **Step 3: Implement.** The existing test that relied on "no peers, no
      session" (if any) is reported as changed with this reason.
- [ ] **Step 4: Run** `cargo test` — Expected: PASS.

### Task 5: Room handle on the relay session

**Files:**

- Modify: `src-core/src/transport/relay.rs`, `src-core/src/transport.rs`
  (export `Room`)

**Interfaces:**

- Consumes: Task 1 (`RoomCode`, `RoomReason`), Task 4 frames.
- Produces:

```text
impl RelayLinks {
    pub fn open_room(&self, code: &RoomCode) -> Result<Room, TransportError>;
    pub fn join_room(&self, code: &RoomCode) -> Result<Room, TransportError>;
}
pub struct Room { .. }
impl Room {
    pub async fn peer(&mut self) -> Result<Fingerprint, RoomReason>;
    pub async fn accept(&mut self) -> Result<DuplexStream, RoomReason>;
    pub async fn dial(&mut self) -> Result<DuplexStream, RoomReason>;
}
```

- No current session gives `TransportError::Closed`; a room already live
  on these links gives `TransportError::Unexpected` (one pairing at a
  time).
- The room state lives in the session's `Table`, so `Cleanup` (session
  ended or replaced) drops it and every pending `Room` call returns
  `RoomReason::Ended` (C17, C3). `ROOM_ERROR` reasons map 1, 2, 3 to
  `Unknown`, `Taken`, `Expired`, any other byte to `Other`. Dropping the
  `Room` clears the state.
- `route`: a `Deliver` from the room peer is handled before the pins
  check and never reaches `on_accept`, even when that id is also trusted
  (C12). Its first new acceptor link goes to `Room::accept`; a second new
  acceptor link ends the room with `SecondLink`. Links the room opened with
  `Room::dial` carry frames as today. `Deliver` from any other id that is
  not trusted is dropped as today, pending pins included.

- [ ] **Step 1: Write the failing tests**, extending the test relay in
      `side`/`wire`: `RoomOpen` stores the code; `RoomJoin` with the stored
      code sends `RoomPeer(other id)` to both sides, else `RoomError(1)`;
      `Send` is forwarded as today. Tests:
  - `room_peers_learn_each_other`: open on A, join on B, `peer()` gives
    the other's fingerprint on both, with no pins on either side.
  - `room_link_carries_bytes`: B `dial()`, A `accept()`, bytes written on
    one stream are read on the other.
  - `room_peer_never_reaches_on_accept`: the room peer is also a trusted
    pin of A; its room link goes to `accept()` and `accepted` stays 0.
  - `second_room_link_fails_the_room`: a second dial from B makes A's next
    `accept()` or `peer()` call give `SecondLink`.
  - `room_error_reasons_map`: injected `RoomError(1|2|3|9)` give
    `Unknown`, `Taken`, `Expired`, `Other`.
  - `ended_session_ends_room`: `Wire::cut` (or aborting the session task)
    makes `peer()` give `Ended`.
  - `route_drops_pending_peer`: a pending pin (not the room peer) sending a
    new acceptor link is dropped, `accepted` stays 0.
  - `one_room_at_a_time`: a second `open_room` while the first `Room` lives
    gives `Unexpected`; after it is dropped, opening works.
- [ ] **Step 2: Run** `cargo test relay` — Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test` — Expected: PASS; the PV-27 relay tests
      unchanged.

### Task 6: Desktop room responder

**Files:**

- Create: `src-core/src/transport/room.rs`
- Modify: `src-core/src/transport.rs` (`pub mod room;`),
  `docs/adr/0002-qr-pairing.md` (amendment)

**Interfaces:**

- Consumes: Tasks 1 to 5.
- Produces:

```text
pub async fn pair_web(links: &RelayLinks, identity: &Identity, name: &str,
                      peers: &Peers, cfg: &Config,
                      show: impl FnOnce(String)) -> Result<Peer, PairError>;
```

with a crate-private `pair_web_within(.., limit: Duration)` that the
tests call with a short limit; `pair_web` passes `ROOM_DEADLINE`.

- Steps: `draw()`; `open_room` (an error is `PairError::Transport`);
  `show(pairing_string(..))`; then, all inside one `timeout(limit, ..)`
  (`Timeout` at the end): `peer()`, `accept()`, a pairing-mode TLS
  accept over the stream (`Tls::new(identity, Trust::Pairing).server()`,
  `PairingLink::new(TlsStream::Server(..))`), `respond_room` with
  `RoomArming { own: identity.fingerprint(), peer, code, secret }`,
  `add_pending(Peer { kind: Kind::Web, .. })`, `confirm_room`, `promote`
  (failure is `PairError::Store`). On every error after `add_pending`,
  `drop_pending`. A `RoomReason` becomes `PairError::Room(reason)`.

- [ ] **Step 1: Write the failing tests** in `room.rs`, over the Task 5
      test relay, with a test initiator built from `join_room`, `peer()`,
      `dial()`, a pairing-mode TLS connect and `initiate_room` plus
      `confirm_room`, which reads the code and secret from the string
      `show` received:
  - `room_pairing_pins_both_as_web`: the desktop result is the browser's
    name with `Kind::Web`, and `peers.contains` is true afterwards.
  - `room_responder_ends_on_hello_without_sending`: the test initiator
    writes `Msg::Hello` instead of a proof; `pair_web_within` returns
    `Protocol`, the initiator reads end of stream, no pin and no pending
    pin remain.
  - `wrong_secret_pins_nothing`: the initiator uses another secret; result
    `Protocol`, `contains` false.
  - `room_responder_fails_at_deadline`: the relay never sends `ROOM_PEER`;
    with a 300 ms limit the result is `Timeout` well before 2 s.
  - `withheld_confirm_leaves_no_pin`: the initiator stops after the names;
    result `Timeout`, and a later `promote` gives `Invalid`.
  - `room_error_is_reported`: an injected `RoomError(3)` gives
    `Room(Expired)`.
  - `no_session_is_transport_error`: `pair_web` on links with no session
    returns `Transport(Closed)` and never calls `show`.
- [ ] **Step 2: Run** `cargo test room` — Expected: FAIL.
- [ ] **Step 3: Implement**, and add to ADR 0002 an "Amendment (PV-30)"
      section: the relay room path takes only `roomProof` as its first
      message, never `hello` or the QR `proof`; it adds the responder proof
      and the bindings of C24.
- [ ] **Step 4: Run every gate** of the Global Constraints. Expected: all
      clean, coverage at least 95 %, wasm build and clippy clean,
      `pnpm lint` clean.
