# PV-07 — WebSocket transport (design)

## Intent

FR-02: a transport layer that carries protocol v1 envelopes (PV-06) between
two devices over WebSocket, with a connection lifecycle, backoff, timeouts
and a bounded send queue. Acceptance (Notion PV-07): reconnect, growing
backoff and timeout are testable; no real clipboard is sent until the link is
secure; real results and limits are recorded.

## Goals

- `src-core/src/transport.rs` (portable, unit-tested with mocks and paused
  Tokio time): `Config`, `Backoff`, `SendQueue`, `TransportError`, a `Link`
  trait and the `run_sender` supervisor.
- `src-core/src/transport/ws.rs`: the WebSocket adapter (`dial`, `Listener`,
  `WsLink`) built on `tokio-tungstenite`, tested over `127.0.0.1`.
- `docs/verification/PV-07.md` with real results and limits.

## Non-goals

- No TLS, no pairing, no verified identity (PV-08).
- No wiring into the clipboard watcher, Tauri state, IPC commands or UI. The
  app does not open port 47321.
- No replay/duplicate window, loop prevention or sequence ordering (sync
  engine).
- No relay transport; the `Link` trait leaves room for one later.

## Anti-goals

- Clipboard text must not leave the machine over plaintext. Until PV-08,
  `dial` and `Listener::bind` refuse any non-loopback address with
  `TransportError::Insecure`. This is a code barrier, not a convention;
  PV-08 removes it when TLS lands.
- Clipboard text never appears in an error, log or panic. `TransportError`
  carries fixed labels only (same rule as `DiscoveryError` and `Rejection`).
- A hostile peer must not make the app allocate without bound: the
  WebSocket message and frame size are capped at `protocol::MAX_FRAME`, and
  the send queue has a fixed capacity.

## Approaches

- **tokio + tokio-tungstenite (picked).** Matches the architecture page
  (Tokio), PV-08 can add rustls through `tokio-rustls` without a rewrite, and
  `tokio::time::pause()` makes backoff and timeout tests exact and instant.
  Cost: one new direct dependency (`tokio-tungstenite`); `tokio` is already
  in the lock through Tauri and becomes a direct dependency with the
  features it needs.
- Sync `tungstenite` + std threads. Matches `mdns.rs`, but timeouts need
  socket read timeouts and timing tests need real sleeps or a hand-made
  clock. Declined.
- A hand-written WebSocket. Declined: security risk, against AGENTS.md.

## Design

### Portable part (`transport.rs`)

- `Config { connect_timeout, reply_timeout, heartbeat, backoff: Backoff,
  queue_cap }` with `Default`: connect 5 s, reply 5 s, heartbeat 15 s,
  backoff 500 ms doubling to a 30 s cap, at most 8 attempts in a row,
  queue 32.
- `Backoff::delay(attempt) -> Option<Duration>`: `base * 2^attempt` capped
  at `cap`; `None` after `max_attempts` failures in a row. The attempt count
  resets only on the first good reply on a link (an `ack` or `pong`), not on
  `hello`, so a peer that greets and then drops or misbehaves cannot keep the
  supervisor retrying forever. No jitter (two devices on a LAN).
- `SendQueue`: a `VecDeque<(Uuid, String)>` of message id and clipboard text
  with a fixed capacity. The id is fixed at `push`, so a resend after
  reconnect carries the same `messageId` (a later dedup window can rely on
  it). `push` drops the oldest entry when full and reports that it did; the
  newest copy matters most. `remove(id)` removes by id, so an ACK for an
  entry that overflow already dropped removes nothing. The lock is never
  held across an `.await`.
- `trait Link { async fn send(&mut self, e: &Envelope) -> Result<(),
  TransportError>; async fn recv(&mut self) -> Result<Envelope,
  TransportError>; }` — native async fn in traits (edition 2024), no `dyn`.
- `run_sender(dial, queue, own_id, cfg)`: the client lifecycle. `dial` is a
  generic `FnMut() -> impl Future<Output = Result<L, TransportError>>`. The
  caller stops it by dropping or aborting the task; the only return is
  `Err(GaveUp)`, and the shared queue keeps its entries so the caller may
  start it again.
  1. Dial with `connect_timeout`; send `hello`, expect `hello` within
     `reply_timeout`. A `hello` carrying our own device id (self-connect) is
     `Unexpected`. Any failure → wait `Backoff::delay`, retry; `None` →
     return `TransportError::GaveUp`.
  2. Connected: if the queue has an entry, send it as `clipboard.sync` and
     wait for the reply within `reply_timeout`. `ack` for that message id →
     remove it; `reject` for it → remove it (resending would be refused
     again); anything else (including a frame we rejected, `Rejected`) or a
     timeout → drop the link and reconnect as a failed attempt, keeping the
     entry.
  3. Queue empty: wait up to `heartbeat` for new work; if none, send `ping`
     and expect `pong` within `reply_timeout`, else reconnect.
  4. Each link numbers its envelopes from 0 in `sequence`.
     New work reaches the supervisor through a `tokio::sync::Notify` paired
     with the shared queue (`Arc<Mutex<SendQueue>>`).

### WebSocket adapter (`transport/ws.rs`)

- `dial(addr, cfg) -> Result<WsLink, TransportError>`: loopback check, TCP
  connect and WebSocket handshake to `ws://addr/` under `connect_timeout`.
- `Listener::bind(addr)` (loopback only) and `Listener::accept(own_id, cfg)
  -> Result<WsLink, TransportError>`, which runs the server side of the
  `hello` exchange.
- `WsLink` sends envelopes as text frames (`protocol::encode`). On receive,
  text or binary payloads go through `protocol::decode`; a `Rejection` is
  answered with its `reject` reply and surfaced as
  `TransportError::Rejected(reason)`; WebSocket ping/pong frames are left to
  tungstenite; a close frame or EOF is `TransportError::Closed`.
- `WebSocketConfig` sets `max_message_size` and `max_frame_size` to
  `protocol::MAX_FRAME`.
- `run_receiver(link, own_id, delivered)`: the server side after `accept`.
  It answers `ping` with `pong`, `clipboard.sync` with `ack` and sends the
  text into a bounded `tokio::sync::mpsc::Sender<String>` given by the
  caller (never to the clipboard in PV-07). It returns on `Closed` or any
  error. Generic over `Link`, so it lives in `transport.rs` and is tested
  with a mock; the loopback tests run it against `run_sender`.
- No check of the peer's device id beyond shape and self-connect: an
  expected-peer check needs verified identity (PV-08).

### Errors

`TransportError`: `Insecure`, `Timeout`, `Closed`, `Io`, `Rejected(Reason)`,
`Unexpected`, `GaveUp`. `Io` drops the underlying error text, so no address
or payload reaches a message.

## Tests

- Portable, with a mock `Link`/dial and `tokio::time::pause()`: backoff
  sequence and cap, give-up after `max_attempts`, reset after success,
  reconnect after timeout, entry kept on timeout and popped on ACK/reject,
  heartbeat ping and pong timeout, queue drops the oldest.
- Loopback, real sockets, short timeouts: handshake and ACK round trip; a
  TCP server that never completes the handshake → `Timeout`; peer closes →
  `Closed`; oversized frame refused; non-loopback dial and bind →
  `Insecure`; malformed frame → peer receives a `reject`.
- Coverage gate stays at 95 % for `src-core`; the adapter is not excluded.

## Left to the builder

- Exact `tokio` features (`net`, `time`, `sync`, `macros`, `rt` for tests)
  and the `tokio-tungstenite` version that matches the locked `tokio`.
- Internal helper names and test layout.
