# PV-31d Receive Budget and Handshake Caps Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Bound the memory, links and pending handshakes that paired and
unpaired peers can take from a receiver.

**Architecture:** A `Budget` owned by `Sink` hands out guards for links and
bytes that return themselves on drop. A `Gate` caps pending handshakes in
front of TLS for the LAN listener, the pairing port and the relay acceptor.
The receiver loop bounds every wait by the transfer deadline.

**Tech Stack:** Rust 2024, tokio, tokio-rustls, existing `uuid` for
randomness; React/TS only for one error text.

**Spec:** `docs/superpowers/specs/2026-12-18-pv-31d-receive-budget-design.md`
and `docs/adr/0003-rich-text-and-files.md`

## Global Constraints

- BASE: `0d9ab1f`, branch `pv-31d-receive-budget`. No commit before phase 7;
  each task is recorded as `BASE..working-tree`.
- Limits: 75 MiB total, 25 MiB per peer, 2 links per peer, 8 links in total,
  8 pending handshakes per gate, 2 per key, LAN 2 s, relay 10 s, pairing TLS
  2 s, pairing confirmation 60 s, `TRANSFER_LIMIT` 60 s.
- No comments in code (AGENTS.md). No new dependency. No wire change.
- Coverage stays at or above 95% lines in `src-app`, `src-core` and `relay`.
- Run Rust commands from `src-core/`.

## Review Focus

- A peer that fills its socket and never reads: its charge and link slot
  must come back by the deadline (Task 3).
- A refused transfer when other peers hold the budget: the sender's own older
  images must survive (Task 2).
- A handshake evicted just as it completes: it yields a link or an error,
  never a leaked gate entry (Task 5).
- A peer removed while its images are held: its charge still returns when the
  images are dropped (Task 1).
- An honest device behind the same IP as two stalled connections: it is
  refused for at most 2 s (Task 6).

---

### Task 1: Budget

**Files:**

- Create: `src-core/src/budget.rs`
- Modify: `src-core/src/lib.rs` (`mod budget;`)

**Interfaces:**

```text
pub const TOTAL_BYTES: u64 = 75 * 1024 * 1024;
pub const PEER_BYTES: u64 = TOTAL_BYTES / 3;
pub const PEER_LINKS: usize = 2;
pub const TOTAL_LINKS: usize = 8;
#[derive(Default)] pub struct Budget { .. }
impl Budget {
    pub fn charge(self: &Arc<Self>, peer: Fingerprint, size: u64) -> Option<Charge>;
    pub fn short(&self, peer: Fingerprint, size: u64) -> u64;
    pub fn link(self: &Arc<Self>, peer: Fingerprint) -> Option<LinkSlot>;
}
pub struct Charge { .. }
impl Charge { pub fn size(&self) -> u64; }
pub struct LinkSlot { .. }
```

`short` is the number of bytes that must come back before `size` fits, the
larger of the peer's and the total's shortfall, 0 when it fits. Both guards
release in `Drop`; a peer's map entry is removed when it reaches zero.

- [ ] **Step 1: Write the failing tests**, where `MIB` is `1024 * 1024` and
      `fp(n)` is `Fingerprint([n; 32])`

```text
peer_share_caps_parallel_transfers
    charge(a, 10 MIB) twice is Some; the third is None; short(a, 10 MIB) == 5 MIB
total_budget_caps_all_peers
    a, b, c each charge PEER_BYTES; charge(d, 1) is None
dropped_charge_returns_to_peer_and_total
    after dropping a's PEER_BYTES charge, charge(a, PEER_BYTES) is Some
huge_size_is_refused_without_overflow
    charge(a, u64::MAX) is None after charge(a, 1)
third_link_from_one_peer_is_refused
    link(a) twice is Some, third is None, and Some again after one drops
ninth_link_in_total_is_refused
    four peers with two links each; link(e) is None
released_peers_leave_no_entry
    after every guard drops, the peer map is empty
```

- [ ] **Step 2: Run** `cargo test --lib budget::` — Expected: compile error,
      `Budget` not found.
- [ ] **Step 3: Implement** the interface with one `Mutex` around the total
      counters and a `HashMap<[u8; 32], (u64, usize)>`.
- [ ] **Step 4: Run** `cargo test --lib budget::` — Expected: 7 passed.

### Task 2: Charged transfers and per-peer images

**Files:**

- Modify: `src-core/src/transport.rs` (`Delivery`, `Assembly`, `assemble`,
  `run_receiver`, `receive`)
- Modify: `src-core/src/sync.rs` (`Images`, `Sink`, `receive`)
- Modify: call sites of `run_receiver` in the tests of `transport.rs`,
  `transport/ws.rs`, `transport/relay.rs`, `sync.rs`, and `images.push` in
  `commands.rs`

**Interfaces:**

- Consumes: `Budget::charge`, `Budget::short`, `Charge`.
- Produces:

```text
Delivery::Image { id: Uuid, picture: Picture, charge: Charge }
pub async fn run_receiver<L: Link>(link: L, own_id: &str, cfg: &Config,
    reserve: impl Fn(u64) -> Option<Charge>, delivered: mpsc::Sender<Delivery>) -> TransportError
impl Images {
    pub fn push(&self, peer: Fingerprint, from: String, picture: Picture, charge: Charge);
    pub fn reserve(&self, budget: &Arc<Budget>, peer: Fingerprint, size: u64) -> Option<Charge>;
}
impl Sink { pub fn accept_image(&self, peer: Fingerprint, from_name: &str, id: Uuid, picture: Picture, charge: Charge); }
Sink.budget: Arc<Budget>   (created inside Sink::new)
```

`Delivery` loses `Clone` and `PartialEq`, because a charge must not be
duplicated; `assembles_multi_chunk_picture` matches on the variant instead.
`Images::reserve` holds the item lock for its whole run: it returns `None`
without evicting when `short` is larger than the sum of that peer's held
charges, otherwise it drops that peer's oldest images until `charge` succeeds.
A failed `try_reserve_exact` is `Reason::TooLarge` and drops the charge.

- [ ] **Step 1: Write the failing tests**

```text
transport.rs
  refused_reservation_rejects_before_storing
      reserve = |_| None, send chunk 0 only: ends Rejected(TooLarge), replies [Hello, reject(t, TooLarge)]
  buffer_is_reserved_once_at_declared_size   (replaces buffer_grows_with_received_chunks_only)
      declared MAX_IMAGE_BYTES: after chunk 0, buf.capacity() == MAX_IMAGE_BYTES
  failed_transfer_returns_its_charge
      out-of-order chunks against a real Budget: after run_receiver ends, charge(peer, PEER_BYTES) is Some
sync.rs
  one_peers_images_never_evict_anothers
      push 1 image for a, then IMAGE_CAP + 1 for b: a's image is still listed, b has IMAGE_CAP
  reserve_evicts_own_oldest_when_share_is_full
      a holds 10 MIB + 10 MIB, reserve(a, 10 MIB) is Some and only the older image is gone
  reserve_keeps_own_images_when_eviction_cannot_help
      b, c hold PEER_BYTES each, d holds 20 MIB, a holds 1 MIB: reserve(a, 10 MIB) is None, a's image remains
  clear_and_remove_return_charges
      after remove and after clear, charge(a, PEER_BYTES) is Some
  duplicate_image_returns_its_charge
      accept_image twice with one id: short(peer, PEER_BYTES) equals one image's size
```

- [ ] **Step 2: Run** `cargo test --lib` — Expected: compile errors for the
      new signatures.
- [ ] **Step 3: Implement**, then update the listed call sites. Existing
      tests that do not test the budget pass a reserve closure over a fresh
      `Budget`.
- [ ] **Step 4: Run** `cargo test --lib` — Expected: `test result: ok`.

### Task 3: Transfer deadline that cannot be stretched

**Files:**

- Modify: `src-core/src/transport.rs` (`receive`)

**Interfaces:**

- Produces: `fn left(open: &Option<Assembly>, frame: Duration) -> Result<Duration, TransportError>`,
  the smaller of `frame` and the time until the transfer's deadline, or
  `Err(Timeout)` when none is left. Every `recv` in the loop uses it with
  heartbeat plus reply timeout, every `send` with the reply timeout.

- [ ] **Step 1: Write the failing tests** (paused clock). `SlowLink` wraps
      `MockLink` and delays every `send` after the greeting.

```text
peer_that_never_reads_is_dropped_by_the_deadline
    send never completes; inbound: Hello, chunk 0, Ping
    run_receiver inside timeout(2 * TRANSFER_LIMIT) returns Timeout within TRANSFER_LIMIT,
    and charge(peer, PEER_BYTES) is Some
busy_peer_cannot_outlast_the_deadline
    send takes 1 s; inbound queued up front: Hello, chunk 0, 200 x Ping
    returns Timeout and elapsed <= TRANSFER_LIMIT + 1 s
idle_peer_that_never_reads_is_dropped
    no transfer open, send never completes; inbound: Hello, Ping
    returns Timeout within reply_timeout + 1 s
```

- [ ] **Step 2: Run** `cargo test --lib transport::tests` — Expected: the
      three new tests fail (timeout elapsed, or elapsed about 200 s).
- [ ] **Step 3: Implement** `left` and use it.
- [ ] **Step 4: Run** the same command — Expected: `test result: ok`.

### Task 4: Link caps

**Files:**

- Modify: `src-core/src/sync.rs` (`receive`)

**Interfaces:**

- Consumes: `Budget::link`, `Sink.budget`. `receive` takes the slot before it
  spawns anything, moves it into the `run_receiver` task, and drops the link
  when there is none.

- [ ] **Step 1: Write the failing tests** in `net_tests`

```text
third_link_is_refused_and_a_closed_one_frees_its_slot
    two greeted links from a stay open; a third dial then greet fails;
    after dropping one, a new link greets within 1 s
lan_and_relay_links_count_as_one_peer
    one LAN link and one duplex link through relay_acceptor stay open on one Sink;
    a third over either path fails to greet
```

- [ ] **Step 2: Run** `cargo test --lib net_tests` — Expected: both fail, the
      third link greets.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same command — Expected: `test result: ok`.

### Task 5: Gate

**Files:**

- Create: `src-core/src/transport/gate.rs`
- Modify: `src-core/src/transport.rs` (`mod gate;`)

**Interfaces:**

```text
pub(crate) const PENDING: usize = 8;
pub(crate) const PENDING_PER_KEY: usize = 2;
pub(crate) struct Gate<K> { .. }            Default, Clone (shared inside)
impl<K: PartialEq> Gate<K> { pub(crate) fn enter(&self, key: K) -> Option<Pass<K>>; }
impl<K> Pass<K> {
    pub(crate) async fn run<T>(self, limit: Duration,
        work: impl Future<Output = Result<T, TransportError>>) -> Result<T, TransportError>;
}
```

`enter` checks the key first, then evicts a random entry when 8 are pending
(`Uuid::new_v4().as_u128() % len`). `run` ends with `Timeout` at `limit` and
with `Closed` when evicted. `Pass` removes its own entry in `Drop`.

- [ ] **Step 1: Write the failing tests**

```text
third_pending_from_one_key_is_refused       enter(1) twice Some, third None, Some after a drop
full_gate_evicts_one_and_admits_the_new     8 keys pending in run(pending()), enter(9) is Some, exactly one run ends Closed
eviction_is_not_always_the_oldest           repeat on fresh gates up to 200 times until an entry other than the first is evicted
run_ends_at_its_limit                       paused clock, run(2 s, pending()) is Err(Timeout) at 2 s
finished_run_leaves_no_entry                after run(.., ready(Ok(()))) the entry list is empty
```

- [ ] **Step 2: Run** `cargo test --lib gate::` — Expected: compile error.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same command — Expected: 5 passed.

### Task 6: LAN listener and pairing port

**Files:**

- Modify: `src-core/src/transport.rs` (`Config`)
- Modify: `src-core/src/transport/ws.rs` (`Listener`, `PairingListener`)
- Modify: `src-core/src/transport/pairing.rs` (`accept_one`)

**Interfaces:**

- Consumes: `Gate<IpAddr>`, `Pass::run`.
- Produces: `Config.accept_timeout: Duration` (default 2 s);
  `fn source(addr: SocketAddr) -> IpAddr` (`addr.ip().to_canonical()`);
  `Listener::accept` and `PairingListener::accept` keep their signatures.

Both listeners share one generic front that owns the TCP listener, the gate
and a `JoinSet`. The whole handshake runs inside the spawned task: TLS plus
the WebSocket upgrade for `Listener`, TLS only for `PairingListener`.
`MAX_HANDSHAKES` goes away; `accept_one` calls `PairingListener::accept`.

- [ ] **Step 1: Write the failing tests** in `ws.rs` and `pairing.rs`

```text
source_is_the_full_canonical_address
    ::ffff:192.168.1.5 equals 192.168.1.5; fe80::1 and fe80::2 differ
third_pending_connection_from_one_address_is_closed
    two silent TCP connections, a third reads EOF within 500 ms
peer_stalled_before_websocket_does_not_block_accept
    a trusted client completes TLS and sends nothing; a second dial succeeds within 1 s
stalled_handshakes_are_closed_at_the_deadline
    accept_timeout 200 ms; a silent client and one that sent half a ClientHello both read EOF within 1 s
slow_confirmation_outlives_the_tls_deadline        (pairing.rs)
    accept_timeout 100 ms, confirmation answers after 400 ms: pairing succeeds
default_deadlines_match_the_adr
    accept_timeout == 2 s, PAIR_TIMEOUT == 60 s
```

- [ ] **Step 2: Run** `cargo test --lib transport::` — Expected: the new
      tests fail or do not compile.
- [ ] **Step 3: Implement**, and move existing accept-side timeout tests from
      `connect_timeout` to `accept_timeout`.
- [ ] **Step 4: Run** the same command — Expected: `test result: ok`.

### Task 7: Relay acceptor

**Files:**

- Modify: `src-core/src/transport.rs` (`Config`)
- Modify: `src-core/src/transport/ws.rs` (`dial_stream`, `accept_stream`)
- Modify: `src-core/src/sync.rs` (`relay_acceptor`)

**Interfaces:**

- Consumes: `Gate<[u8; 32]>`, `Pass::run`.
- Produces: `Config.relay_timeout: Duration` (default 10 s), used by
  `dial_stream` and, through the gate, by the acceptor. `accept_stream` drops
  its own timeout and its `cfg` parameter.

- [ ] **Step 1: Write the failing tests**

```text
third_pending_relay_handshake_for_one_sender_is_closed   (sync.rs)
    three silent duplex streams with one from: the third reads EOF, the first two stay open
slow_relay_handshake_completes                           (ws.rs, paused clock)
    a duplex pair joined by a pump that delays each direction 150 ms plus 1,350 ms of queue:
    dial_stream and the acceptor both succeed, elapsed is over 5 s and under 10 s
stalled_relay_handshake_ends_at_ten_seconds              (sync.rs, paused clock)
    a silent duplex reads EOF at 10 s
```

- [ ] **Step 2: Run** `cargo test --lib relay` — Expected: the new tests
      fail. The slow handshake fails with `Timeout` at 5 s; if it ends under
      5 s instead, raise the queue delay, because the test then proves
      nothing.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --lib`, then
      `cargo test --lib through_go_relay -- --ignored` — Expected: both
      `test result: ok`.

### Task 8: Sender message

**Files:**

- Modify: `src-core/src/sync.rs` (`image_label`), `src-core/src/commands.rs`
  (`FINAL`), `src-app/i18n.ts`
- Test: `src-core/src/sync.rs`, `src-app/App.test.tsx`, `src-app/i18n.test.ts`

Exact copy: code `device has no room for the image`; Thai
`อุปกรณ์ปลายทางไม่มีที่ว่างสำหรับภาพนี้ ให้ลบภาพที่ปลายทางก่อน`; English
`The other device has no room for this image. Remove images there first.`
In `FINAL` the new code replaces `image exceeds 10 MiB`, which no remote
reply produces any more; the local check still shows the old text.

- [ ] **Step 1: Change the tests first:** `image_label` of
      `Rejected(TooLarge)` and `early_rejection_of_large_image_reaches_sender`
      expect the new code; add the new code to the two tables in `src-app`.
- [ ] **Step 2: Run** `cargo test --lib sync::` and `pnpm test` — Expected:
      those tests fail.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** both again — Expected: pass.

### Task 9: Documents and gates

**Files:**

- Create: `docs/verification/PV-31d.md`
- Modify: `docs/adr/0003-rich-text-and-files.md` (one sentence: a transfer
  past the peer's share first evicts that peer's own oldest items when that is
  enough)

- [ ] **Step 1:** Write the verification document: one row per PV-31d
      acceptance criterion with the test that proves it, the gate results, and
      what was not tested (two real machines, a real relay over the internet,
      every platform but Windows).
- [ ] **Step 2:** Format both with `pnpm exec biome format --write <file>` and
      check that only whitespace changed.
- [ ] **Step 3:** Run every gate in AGENTS.md, including both wasm32 clippy
      runs and the Go relay, and record the real results. The wasm browser
      test needs `CHROMEDRIVER`; without it, record **not verified**.
