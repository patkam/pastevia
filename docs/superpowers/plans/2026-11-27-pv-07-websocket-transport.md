# PV-07 WebSocket Transport Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A loopback-only WebSocket transport that carries protocol v1
envelopes with a reconnect lifecycle, growing backoff, timeouts and a bounded
send queue.

**Architecture:** `transport.rs` holds the portable parts (config, backoff,
outbox, errors, the `Link` trait, the `greet`/`run_sender`/`run_receiver`
loops) and is tested with a mock `Link` under paused Tokio time.
`transport/ws.rs` implements `Link` over `tokio-tungstenite` and is tested
over `127.0.0.1`. Nothing is wired into Tauri.

**Tech Stack:** Rust 2024, tokio 1 (already locked at 1.54.1),
tokio-tungstenite 0.30, futures-util 0.3 (already locked at 0.3.34).

**Spec:** `docs/superpowers/specs/2026-11-27-pv-07-websocket-transport-design.md`

## Global Constraints

- `dial` and `Listener::bind` refuse non-loopback addresses with
  `TransportError::Insecure` (until PV-08).
- No clipboard text in any error, `Display`, `Debug`, log or panic.
  `TransportError` holds fixed labels only.
- WebSocket `max_message_size` and `max_frame_size` = `protocol::MAX_FRAME`.
- Defaults: connect 5 s, reply 5 s, heartbeat 15 s, backoff base 500 ms,
  cap 30 s, max 8 failures in a row, queue 32.
- No change to `lib.rs`, IPC, capabilities or UI.
- `cargo cov` gate stays 95 % lines; `transport/ws.rs` is not excluded.
- No commit until phase 7 of `/dev` (the user approves it there); tasks end
  with gates, not commits.
- New Markdown files must pass `pnpm lint` (run `pnpm exec biome check
  --write <file>` after writing one).

## Review Focus

1. A queue entry dropped by overflow while in flight: its late ACK must
   remove nothing and the sender must move on to the next entry. Test:
   `late_ack_after_overflow_removes_nothing` (Task 2).
2. A peer that greets then closes every time: must still give up after 8
   failures. Test: `flapping_peer_gives_up` (Task 2).
3. New work pushed while the sender idles in heartbeat wait: must be sent at
   once, not after 15 s. Test: `push_wakes_idle_sender` (Task 2).
4. The delivery channel is full: the receiver must not ACK before the text
   is delivered. Test: `receiver_acks_only_after_delivery` (Task 2).
5. A frame larger than `MAX_FRAME`: the link errors, no panic, no
   allocation beyond the cap. Test: `oversized_frame_is_refused` (Task 3).

---

### Task 1: Portable building blocks

**Files:**

- Modify: `src-core/Cargo.toml` (add `tokio`)
- Modify: `src-core/src/lib.rs` (add `pub mod transport;` only)
- Create: `src-core/src/transport.rs`

**Interfaces:**

- Consumes: `protocol::{Envelope, Reason}`.
- Produces:
  - `pub struct Config { pub connect_timeout: Duration, pub reply_timeout:
    Duration, pub heartbeat: Duration, pub backoff: Backoff, pub queue_cap:
    usize }` + `Default`.
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub struct Backoff { pub
    base: Duration, pub cap: Duration, pub max_attempts: u32 }` with `pub fn
    delay(&self, failures: u32) -> Option<Duration>`: `None` when `failures
    > = max_attempts`, else `min(base * 2^(failures - 1), cap)`; `failures`
    is ≥ 1.
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum TransportError {
    Insecure, Timeout, Closed, Io, Rejected(Reason), Unexpected, GaveUp }` +
    `Display` with fixed labels + `std::error::Error`.
  - `pub struct Outbox` (`Mutex<VecDeque<(Uuid, String)>>` + `Notify` +
    cap): `pub fn new(cap: usize) -> Self`, `pub fn push(&self, text:
    String) -> bool` (true when the oldest was dropped; calls
    `notify_one`), `pub fn front(&self) -> Option<(Uuid, String)>`, `pub fn
    remove(&self, id: Uuid) -> bool`, `pub fn len(&self) -> usize`,
    `pub(crate) async fn changed(&self)` (awaits the `Notify`).
  - `pub trait Link { async fn send(&mut self, e: &Envelope) -> Result<(),
    TransportError>; async fn recv(&mut self) -> Result<Envelope,
    TransportError>; }` (allow `async_fn_in_trait`).

- [ ] **Step 1: Add the dependency**

`tokio = { version = "1", features = ["sync", "time", "net", "macros", "rt"] }`
in `[dependencies]`; `[dev-dependencies] tokio = { version = "1", features =
["test-util", "rt-multi-thread"] }`.

- [ ] **Step 2: Write the failing tests** (in `transport.rs` `mod tests`)

```rust
#[test]
fn backoff_doubles_to_cap_then_gives_up() {
    let b = Config::default().backoff;
    let ms: Vec<_> = (1..=7).map(|f| b.delay(f).unwrap().as_millis()).collect();
    assert_eq!(ms, [500, 1000, 2000, 4000, 8000, 16000, 30000]);
    assert_eq!(b.delay(8), None);
}

#[test]
fn outbox_drops_oldest_and_removes_by_id() {
    let o = Outbox::new(2);
    assert!(!o.push("a".into()));
    let (a, _) = o.front().unwrap();
    assert!(!o.push("b".into()));
    assert!(o.push("c".into()));            // "a" dropped
    assert!(!o.remove(a));                  // late id removes nothing
    assert_eq!(o.front().unwrap().1, "b");
    let (b, _) = o.front().unwrap();
    assert!(o.remove(b));
    assert_eq!(o.len(), 1);
}

#[test]
fn errors_show_fixed_labels() {
    assert_eq!(TransportError::Insecure.to_string(), "insecure address");
    assert_eq!(TransportError::Rejected(Reason::TooLarge).to_string(), "rejected");
}
```

- [ ] **Step 3: Run** `cargo test transport::` — expect compile failure
      (module missing).
- [ ] **Step 4: Implement** the Produces items above. Labels: `insecure
  address`, `timed out`, `closed`, `i/o error`, `rejected`, `unexpected
  message`, `gave up`.
- [ ] **Step 5: Run** `cargo test transport::` — expect 3 passed.

### Task 2: Lifecycle loops

**Files:**

- Modify: `src-core/src/transport.rs`

**Interfaces:**

- Consumes: Task 1 items; `Envelope::ack`, `protocol::Body`.
- Produces:
  - `pub async fn greet<L: Link>(link: &mut L, own_id: &str, seq: &mut u64,
    timeout: Duration) -> Result<(), TransportError>`: send `hello`, then
    expect `hello` within `timeout`; anything else → `Unexpected`; a
    `hello` whose `origin_device_id == own_id` → `Unexpected`.
  - `pub async fn run_sender<L, D, F>(dial: D, outbox: &Outbox, own_id:
    &str, cfg: &Config) -> TransportError where L: Link, D: FnMut() -> F,
    F: Future<Output = Result<L, TransportError>>` — returns only `GaveUp`.
  - `pub async fn run_receiver<L: Link>(link: L, own_id: &str, cfg: &Config,
    delivered: tokio::sync::mpsc::Sender<String>) -> TransportError`:
    `greet` first, then loop: `ping` → `pong`; `clipboard.sync` →
    `delivered.send(text).await` then `ack`; anything else → continue;
    returns the first error (a dropped `delivered` receiver → `Closed`).
- Deviation from the spec, recorded: the `hello` exchange lives in `greet`,
  called by both loops, so `Listener::accept` (Task 3) only does the
  WebSocket handshake.

Sender algorithm (the part the signature does not fix):

```text
failures = 0
loop:
  link = timeout(connect_timeout, dial()) then greet(reply_timeout)
  on error -> failures += 1; d = backoff.delay(failures)?: else return GaveUp; sleep(d); continue
  loop (connected):
    if let Some((id, text)) = outbox.front():
      send clipboard.sync{text} with messageId = id
      reply = timeout(reply_timeout, link.recv())
      Ack{id} | Reject{Some(id)} -> outbox.remove(id); failures = 0
      Ack{other id} -> continue          // late ACK, entry already gone
      else -> break (failure)
    else:
      select { outbox.changed() -> continue, sleep(heartbeat) -> ping }
      pong within reply_timeout -> failures = 0, else break (failure)
  failures += 1; backoff as above
```

Mock for tests: `struct MockLink { rx: mpsc::UnboundedReceiver<Result<Envelope,
TransportError>>, tx: mpsc::UnboundedSender<Envelope> }`; `recv` on a closed
`rx` → `Closed`. A test-side `peer()` helper answers through the other ends.
Tests use `#[tokio::test(start_paused = true)]`.

- [ ] **Step 1: Write the failing tests** — names and assertions:
  - `sends_then_removes_on_ack`: one push, peer greets and ACKs → `outbox.len() == 0`.
  - `keeps_entry_and_reconnects_on_timeout`: link 1 greets, never replies;
    link 2 ACKs → dial called twice, both `clipboard.sync` carry the same
    `message_id`, outbox empty.
  - `removes_on_reject`: peer replies `reject` with that id → outbox empty.
  - `backoff_delays_then_gives_up`: dial always `Err(Io)` → returns
    `GaveUp`; dial called 8 times; gaps between calls (tokio `Instant`) are
    `[500, 1000, 2000, 4000, 8000, 16000, 30000]` ms.
  - `flapping_peer_gives_up`: every link greets then returns `Closed` →
    `GaveUp` after 8 dials.
  - `good_reply_resets_failures`: 3 failed dials, then a link that ACKs,
    then failing dials → gap after the reset is 500 ms again.
  - `self_connect_is_a_failure`: peer `hello` uses our own id → second dial
    happens after 500 ms.
  - `heartbeat_pings_and_reconnects_without_pong`: empty outbox → a `ping`
    is sent at 15 s; no `pong` → redial at 15 s + 5 s + 500 ms.
  - `push_wakes_idle_sender`: idle sender; push at t = 1 s →
    `clipboard.sync` sent before t = 2 s.
  - `late_ack_after_overflow_removes_nothing`: cap 1, entry A in flight,
    push B (drops A), peer ACKs A → B still queued, then B is sent.
  - `receiver_acks_and_delivers`: `clipboard.sync` "สวัสดี" → `delivered`
    yields it, peer gets `ack` with that id.
  - `receiver_answers_ping`: `ping` → `pong`.
  - `receiver_acks_only_after_delivery`: `delivered` capacity 1 and full →
    no `ack` until the test reads one item.
  - `receiver_returns_on_close`: inbound closed → returns `Closed`.
- [ ] **Step 2: Run** `cargo test transport::` — expect the new tests to fail.
- [ ] **Step 3: Implement** `greet`, `run_sender`, `run_receiver`.
- [ ] **Step 4: Run** `cargo test transport::` — expect all pass.

### Task 3: WebSocket adapter

**Files:**

- Modify: `src-core/Cargo.toml` (add `tokio-tungstenite = { version =
  "0.30", default-features = false, features = ["connect", "handshake"] }`,
  `futures-util = { version = "0.3", default-features = false, features =
  ["sink", "std"] }`)
- Create: `src-core/src/transport/ws.rs` (`mod ws; pub use ws::{dial,
  Listener, WsLink};` in `transport.rs`)

**Interfaces:**

- Consumes: Task 1/2 items, `protocol::{encode, decode, MAX_FRAME}`.
- Produces:
  - `pub async fn dial(addr: SocketAddr, own_id: &str, cfg: &Config) ->
    Result<WsLink, TransportError>`: loopback check, then TCP connect +
    client handshake to `ws://{addr}/`, both under `connect_timeout`.
  - `pub struct Listener` with `pub async fn bind(addr: SocketAddr) ->
    Result<Self, TransportError>` (loopback check), `pub fn local_addr(&self)
    -> SocketAddr`, `pub async fn accept(&self, own_id: &str, cfg: &Config)
    -> Result<WsLink, TransportError>` (TCP accept + server handshake under
    `connect_timeout`).
  - `pub struct WsLink` implementing `Link`. It stores `own_id` so `recv`
    can answer a bad frame itself. `send` = text frame of `encode`; `recv` =
    next Text/Binary through `decode`; on `Rejection` it sends
    `rejection.reply(&own_id, 0)` and returns `Err(Rejected(reason))`.
    Ping/Pong frames are skipped; Close or end of stream → `Closed`; any
    tungstenite error → `Io` (text dropped).
  - `WebSocketConfig::default().max_message_size(Some(MAX_FRAME))
    .max_frame_size(Some(MAX_FRAME))` on both sides.

- [ ] **Step 1: Write the failing tests** (`ws.rs` `mod tests`, real time,
      `#[tokio::test(flavor = "multi_thread")]`, short timeouts):
  - `round_trip_over_loopback`: bind `127.0.0.1:0`; spawn accept +
    `run_receiver`; spawn `run_sender` with `|| dial(addr, A, &cfg)`; push
    "สวัสดี\r\n🙂" → `delivered` yields it within 2 s; outbox empty.
  - `rejects_non_loopback`: `dial("192.168.1.5:47321")` and
    `Listener::bind("0.0.0.0:0")` → `Err(Insecure)`.
  - `dial_times_out_on_silent_server`: std `TcpListener` that accepts and
    never writes; `connect_timeout` 200 ms → `Err(Timeout)`.
  - `closed_when_peer_drops`: accept then drop the server link → client
    `recv` → `Err(Closed)`.
  - `malformed_frame_gets_reject`: raw `tokio_tungstenite::client_async`
    sends text `"{"` → server `recv` returns `Err(Rejected(Malformed))`, and
    the raw client reads a frame that decodes to `Body::Reject { reason:
    Malformed, .. }`.
  - `oversized_frame_is_refused`: raw client (no size cap) sends
    `MAX_FRAME + 1` bytes → server `recv` returns `Err(_)`, no panic.
- [ ] **Step 2: Run** `cargo test transport::ws` — expect failures.
- [ ] **Step 3: Implement** `dial`, `Listener`, `WsLink`.
- [ ] **Step 4: Run** `cargo test` — expect all pass.

### Task 4: Gates and verification record

**Files:**

- Create: `docs/verification/PV-07.md` (same layout as `PV-06.md`: what
  was built, acceptance table mapping each Notion criterion to test names,
  gates table with real numbers, known limits).

- [ ] **Step 1: Run every gate** from the repo root and `src-core`:
      `pnpm lint`, `pnpm test`, `pnpm build`, `cargo fmt --check`,
      `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo cov`.
      Expected: all pass, `cargo cov` ≥ 95 %.
- [ ] **Step 2: Write** `PV-07.md` with the real numbers read from the
      output. Known limits to record: plaintext `ws://`, loopback only; no
      TLS/pairing/identity (PV-08); no dedup or loop prevention; not wired into
      the app; no jitter; Windows only.
- [ ] **Step 3: Run** `pnpm exec biome check --write docs/verification/PV-07.md`
      then `pnpm lint` — expect no errors.
