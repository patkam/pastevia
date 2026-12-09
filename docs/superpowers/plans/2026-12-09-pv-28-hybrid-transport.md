# PV-28 Hybrid LAN and Relay Transport Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Send text and images to a paired device on another network
through the PV-26 relay when the LAN fails, with one message id per send so
a path switch never delivers twice.

**Architecture:** A relay session (one TLS 1.3 connection to the relay,
pinned by SHA-256) carries many links; each link is a `tokio::io::duplex`
pair under the PV-27 `dial_stream` / `accept_stream`. A 5-byte header
(role, link id) in each SEND/DELIVER payload keeps links apart. The send
commands try LAN addresses, then the relay, reusing one message id; the
receiver's existing `Seen` drops the second copy.

**Tech Stack:** Rust 2024, tokio, rustls 0.23 (ring), tokio-rustls 0.26,
tokio-tungstenite 0.30, React + TypeScript + Vitest, Go relay (unchanged).

**Spec:** `docs/superpowers/specs/2026-12-09-pv-28-hybrid-transport-design.md`

## Global Constraints

- No comments in code or config, Rust doc comments and `// SAFETY:`
  included (AGENTS.md). Names and tests carry intent.
- No new dependency. No cryptography of our own.
- No change under `relay/`.
- Relay protocol from PV-26: TLS 1.3, ALPN `pastevia-relay/1`, frame = 4-byte
  big-endian length (1 to 512 KiB) then kind byte: HELLO `0x01` (1 to 64 ids
  of 32 bytes), SEND `0x02` (target 32 + payload ≥ 1), DELIVER `0x03`
  (sender 32 + payload), PING `0x04`, PONG `0x05`, NACK `0x06` (target 32 +
  reason 1). NACK 1 = undeliverable (final), NACK 2 = busy (retry).
- Relay device id = full 32-byte `Fingerprint`, never `device_id()`.
- Empty relay setting: no connection to any server.
- `cargo clippy --all-targets -- -D warnings` clean; coverage ≥ 95 % for
  `src-core` (`cargo cov`) and `src-app` (`pnpm test`).
- `/dev` phase 4: no commits. BASE = `9c1611d`. Close each task with
  `.claude/skills/dev/scripts/task-done-checked <plan> <N> 9c1611d -- <one test command>`.
- Windows only; nothing claimed for other platforms or for two real
  networks.

## Review Focus

- A relay host that does not resolve or answer: a send ends with "device
  offline" within `SEND_LIMIT`, never hangs. Test in Task 6:
  `unreachable_relay_is_bounded_by_limit`.
- The user clears the relay setting while a session is up: the session
  closes and nothing reconnects. Test in Task 5:
  `clearing_setting_closes_session`.
- A device revoked while the session is up can no longer reach this one:
  the session restarts with the new HELLO list. Test in Task 5:
  `revoke_restarts_with_new_list`.
- A pin pasted with spaces around it or in upper case is accepted and
  stored as 64 lowercase hex. Test in Task 2:
  `pin_is_trimmed_and_lowercased`.
- A 1 MiB image through the relay arrives whole in SEND frames of at most
  64 KiB. Test in Task 4: `large_link_write_is_cut_at_64k`.

---

### Task 1: One message id per send

**Files:**

- Modify: `src-core/src/sync.rs` (`send_once`, `send_image_once`,
  `send_to`, `send_image_to`, tests in `net_tests`)
- Modify: `src-core/src/lib.rs` (`send_text`, `send_image`, auto-sync send)

**Interfaces:**

- Produces:
  - `send_once<L: Link>(link: &mut L, own_id: &str, id: Uuid, text: String, cfg: &Config) -> Result<(), SendError>`
  - `send_image_once<L: Link>(link: &mut L, own_id: &str, id: Uuid, picture: &Picture, cfg: &Config) -> Result<(), SendError>`
  - `send_to(addr, expected, own_id, tls, id: Uuid, text, cfg)` and
    `send_image_to(addr, expected, own_id, tls, id: Uuid, picture, cfg)`,
    same returns as today.

- [ ] **Step 1: Write the failing tests** in `sync.rs` `net_tests`, using the
      existing `serve` + `recording` helpers:

```text
same_id_over_two_links_is_accepted_once:
  serve a receiver; send_to twice with one Uuid and the same text
  assert inbox.list().len() == 1
new_id_per_link_is_accepted_twice:
  same run with two Uuids (the control for the test above)
  assert inbox.list().len() == 2
same_image_id_twice_is_stored_once:
  send_image_to twice with one Uuid
  assert images.list().len() == 1
```

- [ ] **Step 2: Run** `cargo test --manifest-path src-core/Cargo.toml same_id`
      Expected: compile error (arity of `send_to`).
- [ ] **Step 3: Add the `id: Uuid` parameter** to the four functions; drop
      `Uuid::new_v4()` inside them. In `lib.rs` create `let msg = Uuid::new_v4();`
      once per command (and once per auto-sync text) before `send_first`, and pass
      it to every attempt. Fix existing tests to pass an id.
- [ ] **Step 4: Run** `cargo test --manifest-path src-core/Cargo.toml` and
      expect all pass.
- [ ] **Step 5: Close the task** with `task-done-checked <plan> 1 9c1611d --
  cargo test --manifest-path src-core/Cargo.toml`.

### Task 2: Relay setting and IPC

**Files:**

- Modify: `src-core/src/settings.rs`
- Modify: `src-core/src/lib.rs` (two commands, `generate_handler!`)
- Modify: `src-core/build.rs` (command list)
- Modify: `src-core/capabilities/default.json`
- Generated by build: `src-core/permissions/autogenerated/relay_config.toml`,
  `set_relay.toml`

**Interfaces:**

- Produces:
  - `pub struct Relay { pub addr: String, pub pin: String }` (Clone,
    PartialEq, Debug, Serialize, Deserialize, `deny_unknown_fields`)
  - `impl Relay { pub fn pin_bytes(&self) -> [u8; 32]; pub fn host(&self) -> &str; pub fn port(&self) -> u16 }`
  - `Settings.relay: Option<Relay>` with `#[serde(default)]`
  - `pub fn relay_input(addr: &str, pin: &str) -> Result<Relay, String>`;
    error text `pub const BAD_RELAY: &str = "invalid relay";`
  - Tauri commands `relay_config() -> Option<Relay>` and
    `set_relay(relay: Option<RelayArgs>) -> Result<(), String>` where
    `RelayArgs { addr: String, pin: String }`. `set_relay` saves, then calls
    `RelayControl::set` (Task 5; until then it only saves).

- [ ] **Step 1: Write the failing tests** in `settings.rs`:

```text
relay_accepts_name_ipv4_and_bracketed_ipv6:
  "relay.example.com:47400", "192.0.2.1:1", "[::1]:65535" -> Ok
relay_rejects_bad_addr:
  "", ":47400", "host", "host:0", "host:65536", "ho st:1", "a/b:1",
  "::1:47400", 254-byte host -> Err(BAD_RELAY)
relay_rejects_bad_pin:
  63 hex, 65 hex, 64 chars with 'g' -> Err(BAD_RELAY)
pin_is_trimmed_and_lowercased:
  "  " + 64 upper hex + "\n" -> Ok, pin == lowercase, pin_bytes round-trips
old_settings_file_without_relay_loads:
  existing JSON without "relay" -> relay == None, other fields kept
invalid_relay_in_file_is_dropped_keeping_the_rest:
  JSON with relay.pin "xyz" and name "Desk" -> relay None, name "Desk"
```

- [ ] **Step 2: Run** `cargo test --manifest-path src-core/Cargo.toml relay_`
      Expected: compile errors.
- [ ] **Step 3: Implement** `Relay`, `relay_input` (trim both inputs; host
      rules from the spec; parse IPv6 only in brackets; lowercase the pin), the
      load path (parse, then set `relay = None` when it fails `relay_input`,
      before `is_valid`), the two commands, `build.rs` entries and capability
      lines `allow-relay-config`, `allow-set-relay`.
- [ ] **Step 4: Add an allow-list test** next to any existing capability
      test (or a new one in `lib.rs` tests): parse `capabilities/default.json` as
      JSON, take `permissions` as a set, and assert it equals the set built from
      the command list in `build.rs` mapped to `allow-<kebab>`. Mutation control:
      add `"allow-set-relay-extra"` to a copy of the set and assert inequality.
- [ ] **Step 5: Run** `cargo test --manifest-path src-core/Cargo.toml`, expect
      pass; close with `task-done-checked <plan> 2 9c1611d -- cargo test --manifest-path src-core/Cargo.toml`.

### Task 3: Relay frames and pinned connect

**Files:**

- Create: `src-core/src/transport/relay.rs` (frames, connect; tests at the
  end of the file)
- Modify: `src-core/src/transport.rs` (`mod relay;` and re-exports)
- Modify: `src-core/src/transport/tls.rs` (`Trust::Exact(Fingerprint)`)

**Interfaces:**

- Consumes: `Relay` (Task 2), `Identity`, `Fingerprint`, `Config`.
- Produces:
  - `pub(crate) enum Frame { Hello(Vec<[u8; 32]>), Send([u8; 32], Vec<u8>), Deliver([u8; 32], Vec<u8>), Ping, Pong, Nack([u8; 32], u8) }`
  - `pub(crate) async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, f: &Frame) -> std::io::Result<()>`
  - `pub(crate) async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> std::io::Result<Frame>`
    (length 0, over `MAX_FRAME = 512 * 1024`, unknown kind or bad body →
    `InvalidData`)
  - `pub(crate) const MAX_HELLO: usize = 64;`
  - `pub(crate) fn relay_client(identity: &Identity, pin: Fingerprint) -> Arc<ClientConfig>`
    (TLS 1.3 only, ALPN `b"pastevia-relay/1"`, client cert, verifier
    `Trust::Exact(pin)` that accepts only that fingerprint)
  - `pub(crate) async fn connect(relay: &Relay, identity: &Identity, peers: &[Fingerprint], cfg: &Config) -> Result<tokio_rustls::client::TlsStream<TcpStream>, TransportError>`:
    TCP connect, TLS with SNI from `relay.host()` (IP literal → IP server
    name), write HELLO with the first `MAX_HELLO` fingerprints, all under
    `cfg.connect_timeout`. Pin mismatch → `Untrusted`.

- [ ] **Step 1: Write the failing tests** with a test-only fake relay: a
      rustls server (rcgen certificate, `RequireAnyClientCert`-style verifier
      that accepts any P-256 cert, ALPN `pastevia-relay/1`) on `127.0.0.1:0`.

```text
frames_round_trip: every Frame variant -> write_frame -> read_frame == same
zero_length_frame_is_rejected / oversized_frame_is_rejected /
unknown_kind_is_rejected: read_frame -> Err(kind InvalidData)
hello_lists_full_fingerprints:
  connect with 2 peers; fake reads Hello(ids); ids == [fp_a.0, fp_b.0]
hello_is_capped_at_64: 70 peers -> fake sees 64 ids
client_cert_is_device_identity: fake's peer cert SHA-256 == identity.fingerprint()
alpn_is_pastevia_relay: fake's negotiated ALPN == b"pastevia-relay/1"
wrong_pin_is_untrusted: pin of another cert -> Err(Untrusted)
silent_relay_times_out: TCP listener that never answers -> Err(Timeout)
  within connect_timeout (tokio paused time)
```

- [ ] **Step 2: Run** `cargo test --manifest-path src-core/Cargo.toml relay::`
      and expect compile errors.
- [ ] **Step 3: Implement** the items above. `Trust::Exact` is matched in
      `Verifier::check` and `Tls::new` treats it like `Pairing` for `peers`.
- [ ] **Step 4: Run** the tests, expect pass. Close with
      `task-done-checked <plan> 3 9c1611d -- cargo test --manifest-path src-core/Cargo.toml relay::`.

### Task 4: Links over one relay session

**Files:**

- Modify: `src-core/src/transport/relay.rs`

**Interfaces:**

- Consumes: `Frame`, `read_frame`, `write_frame` (Task 3), `dial_stream`,
  `WsLink<S>`, `Peers`.
- Produces:
  - constants `ROLE_DIALER: u8 = 0`, `ROLE_ACCEPTOR: u8 = 1`,
    `MAX_CHUNK: usize = 64 * 1024`, `MAX_ACCEPTED: usize = 4`,
    `PING_AFTER: Duration = 30 s`
  - `pub struct RelayLinks` (`Default`, shared as `Arc<RelayLinks>`) with
    `pub async fn dial(&self, peer: Fingerprint, own_id: &str, tls: &Tls, cfg: &Config) -> Result<WsLink<DuplexStream>, TransportError>`
    (`Closed` at once when no session is up) and
    `pub fn take_nack(&self, peer: &Fingerprint) -> Option<u8>` (last NACK
    reason seen for that peer since the call before).
  - `pub(crate) async fn run_session<S, A>(io: S, links: Arc<RelayLinks>, peers: Peers, on_accept: A, cfg: &Config) -> TransportError`
    where `S: AsyncRead + AsyncWrite + Unpin + Send`, `A: Fn(Fingerprint, DuplexStream) + Send + Sync`.
    Returns when the session ends; every link of the session ends with it.

Rules (from the spec): payload = role byte, 4-byte big-endian link id, link
bytes; role 0 + unknown id from a paired peer → new accepted link handed to
`on_accept`; role 1 + unknown id, or sender not in `peers` → dropped; a
fifth accepted link per peer ends the oldest; outbound link bytes cut at
`MAX_CHUNK`; each link has a bounded inbound queue and a full queue ends
that link only; NACK 1 or 2 for a target ends its links and is stored for
`take_nack`; PING after `PING_AFTER` with nothing written; no frame read
for `PING_AFTER + cfg.reply_timeout` ends the session; any read or write
error ends the session.

- [ ] **Step 1: Write the failing tests** with an in-memory relay core in
      the test module (two `duplex` pairs, routes SEND from A as DELIVER to B
      by target id, can inject NACK, drop or stall). Make it
      `#[cfg(test)] pub(crate)` so Task 6 reuses it:

```text
text_crosses_relay_between_two_sessions:
  A dials B via RelayLinks, send_once; B's on_accept link runs
  run_receiver; Delivery::Text arrives once with the sent id
both_sides_dial_at_once: A dials B and B dials A at the same time;
  both sends succeed, each receiver gets exactly its one message
unknown_acceptor_link_is_dropped: inject DELIVER role 1 unknown id;
  no on_accept call, session stays up (a later send still works)
unpaired_sender_is_dropped: DELIVER from a fingerprint not in peers;
  no on_accept call
fifth_accepted_link_ends_oldest: 5 role-0 link ids; first link reads EOF
large_link_write_is_cut_at_64k: 1 MiB image via send_image_once;
  every SEND payload len <= 5 + MAX_CHUNK; image arrives whole
full_link_queue_ends_only_that_link: stall one accepted link's reader;
  that link ends, a second link to the same session still delivers
nack1_ends_links_and_is_stored: relay answers NACK(B,1);
  dial's link errors, take_nack(B) == Some(1), then None
nack2_ends_links_and_is_stored: same with 2
session_loss_ends_links: drop relay side; open link recv -> Err
ping_after_idle: paused time, advance PING_AFTER; relay sees Ping
silent_relay_ends_session: paused time, advance PING_AFTER + reply_timeout
  with no frame from relay; run_session returns
dial_without_session_is_closed: RelayLinks::default().dial -> Err(Closed)
```

- [ ] **Step 2: Run** `cargo test --manifest-path src-core/Cargo.toml relay::`
      and expect failures.
- [ ] **Step 3: Implement** `RelayLinks` and `run_session` (one task owns
      the TLS stream; links talk to it through bounded mpsc channels; the link
      table is keyed by `(peer, role, link id)`).
- [ ] **Step 4: Run** the tests and expect pass. Close with
      `task-done-checked <plan> 4 9c1611d -- cargo test --manifest-path src-core/Cargo.toml relay::`.

### Task 5: Session supervisor and app wiring

**Files:**

- Modify: `src-core/src/transport/relay.rs` (supervisor)
- Modify: `src-core/src/transport.rs` (`Backoff::capped`)
- Modify: `src-core/src/sync.rs` (extract `receive` from `serve`)
- Modify: `src-core/src/lib.rs` (manage state, spawn, restart on pair,
  revoke and `set_relay`)

**Interfaces:**

- Consumes: `connect`, `run_session`, `RelayLinks` (Tasks 3–4), `Relay`.
- Produces:
  - `impl Backoff { pub fn capped(&self, failures: u32) -> Duration }`
    (same as `delay`, but the cap instead of `None`)
  - `pub struct RelayControl` with `pub fn new(relay: Option<Relay>) -> Self`,
    `pub fn set(&self, relay: Option<Relay>)`, `pub fn restart(&self)`,
    backed by `tokio::sync::watch`.
  - `pub async fn run_relay<C, F, A>(control: &RelayControl, peers: Peers, connect: C, links: Arc<RelayLinks>, on_accept: A, cfg: Config)`
    where `C: FnMut(Relay, Vec<Fingerprint>) -> F`,
    `F: Future<Output = Result<impl AsyncRead + AsyncWrite + Unpin + Send, TransportError>>`.
    Waits while the setting is `None` or `peers` is empty; else connects
    and runs `run_session`; on end waits `cfg.backoff.capped(failures)`;
    any `set` or `restart` ends the current session at once and starts
    over. Never returns.
  - `pub fn receive<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(link: WsLink<S>, own_id: String, peers: &Peers, sink: Arc<Sink>, cfg: Config)`
    (spawns what `serve` spawns today per link; `serve` calls it).

- [ ] **Step 1: Write the failing tests** (fake `connect` closures that
      count calls and return `duplex` ends):

```text
no_setting_makes_no_connection: control None, 60 s paused -> 0 calls
no_peers_makes_no_connection: setting Some, empty peers -> 0 calls
lost_session_reconnects_at_cap: connect fails 10 times; delays follow
  Backoff and stay at cap after max_attempts (11th call happens)
clearing_setting_closes_session: session up, control.set(None) ->
  relay side reads EOF, no further connect call
setting_change_restarts: set(other relay) -> connect called with it
revoke_restarts_with_new_list: revoke peer B, control.restart() ->
  next connect gets peers without B
capped_backoff_never_gives_up: Backoff::capped(100) == cap
accepted_relay_link_reaches_sink: on_accept -> accept_stream -> receive;
  Sink inbox gets the text
```

- [ ] **Step 2: Run** `cargo test --manifest-path src-core/Cargo.toml relay::`
      and expect failures.
- [ ] **Step 3: Implement**; in `lib.rs` manage `RelayControl` and
      `Arc<RelayLinks>`, spawn `run_relay` in setup when trust is ready with the
      real `connect` and an `on_accept` that runs `accept_stream` then
      `sync::receive` into the app `Sink`; call `restart()` after a successful
      pairing answer/connect and after `revoke_device`; `set_relay` calls `set`.
- [ ] **Step 4: Run** `cargo test --manifest-path src-core/Cargo.toml` and
      expect pass. Close with `task-done-checked <plan> 5 9c1611d -- cargo test --manifest-path src-core/Cargo.toml`.

### Task 6: LAN first, then relay

**Files:**

- Modify: `src-core/src/commands.rs` (`send_candidates`, new
  `send_hybrid`)
- Modify: `src-core/src/sync.rs` (`send_relay`, `send_image_relay`)
- Modify: `src-core/src/autosync.rs` (`targets` with relay)
- Modify: `src-core/src/lib.rs` (`send_text`, `send_image`, auto-sync)

**Interfaces:**

- Consumes: `RelayLinks::dial`, `take_nack` (Task 4); id-taking `send_once`
  (Task 1).
- Produces:
  - `pub const LAN_REACH: Duration = Duration::from_secs(2);`
  - `pub enum Route { Lan(SocketAddr), Relay }`
  - `pub enum RelayTry { Retry, Final(&'static str) }`
  - `pub const RELAY_TRIES: usize = 3;`
  - `pub async fn send_hybrid<L, LF, R, RF>(addrs: &[SocketAddr], limit: Duration, lan: L, relay: Option<R>) -> Result<Route, String>`
    with `L: FnMut(SocketAddr) -> LF`, `LF: Future<Output = Result<(), &'static str>>`,
    `R: FnMut() -> RF`, `RF: Future<Output = Result<(), RelayTry>>`.
    LAN errors in `FINAL` (`"text exceeds 64 KiB"`, `"image exceeds 10 MiB"`,
    `"unsupported image"`, `"device does not support images"`) stop at once;
    any other LAN error tries the next address, then the relay. Relay:
    up to `RELAY_TRIES` calls while `Retry`; `Final(e)` stops with `e`;
    exhausted or no relay → today's last error, `"device offline"` when
    none. Everything under `limit`.
  - `send_candidates(peers, devices, id, last, relay_on: bool)`: empty
    address list is `Ok` when `relay_on`.
  - `AutoSync::targets(&self, peers, devices, last, relay_on: bool)`.
  - `pub async fn send_relay(links: &RelayLinks, peer: Fingerprint, own_id: &str, tls: &Tls, id: Uuid, text: String, cfg: &Config) -> Result<(), RelayTry>`
    and `send_image_relay(..., id, picture: &Picture, cfg)`: dial, then the
    `*_once` call; `Rejected` → `Final(label)`; `Untrusted` →
    `Final("device not trusted")`; `take_nack(peer) == Some(1)` →
    `Final("device offline")`; anything else → `Retry`.
  - With a relay set, LAN attempts use
    `Config { connect_timeout: LAN_REACH, ..Config::default() }`.

- [ ] **Step 1: Write the failing tests** in `commands.rs` (fake closures)
      and `sync.rs` (real links):

```text
lan_success_skips_relay: relay closure never called, Ok(Route::Lan(a))
lan_offline_falls_to_relay: Ok(Route::Relay)
lan_no_reply_falls_to_relay_with_same_id: closures record ids; equal
rejected_on_lan_is_final: "text exceeds 64 KiB" -> Err, relay not called
relay_retries_up_to_three: Retry x3 -> Err("device offline"), 3 calls
relay_final_stops_at_once: Final("device offline") -> 1 call
no_relay_keeps_lan_errors: relay None, LAN "no reply from device" -> same Err
unreachable_relay_is_bounded_by_limit: relay future never completes;
  paused time; Err("device offline") at limit
empty_addrs_with_relay_is_ok / empty_addrs_without_relay_is_offline
autosync_targets_include_relay_only_peers_when_relay_on
lan_ack_lost_then_relay_is_received_once (sync.rs, dedup regression):
  LAN link through a proxy that drops the Ack; send_hybrid falls to the
  relay (in-memory relay from Task 4); receiver inbox.len() == 1
  control: same run where the relay attempt uses a fresh Uuid -> 2
```

- [ ] **Step 2: Run** `cargo test --manifest-path src-core/Cargo.toml send_hybrid`
      (and the named tests) and expect failures.
- [ ] **Step 3: Implement**; wire `send_text`, `send_image` and the
      auto-sync sender in `lib.rs` to `send_hybrid` with one `msg` id per send;
      `relay_on` = `RelayControl` holds `Some`; relay success leaves `LastGood`
      alone.
- [ ] **Step 4: Run** `cargo test --manifest-path src-core/Cargo.toml` and
      expect pass. Close with `task-done-checked <plan> 6 9c1611d -- cargo test --manifest-path src-core/Cargo.toml`.

### Task 7: Relay setting UI and send button

**Files:**

- Create: `src-app/RelaySetting.tsx`, `src-app/RelaySetting.test.tsx`
- Modify: `src-app/Incoming.tsx` (render `RelaySetting` next to the
  history settings)
- Modify: `src-app/Pairing.tsx` (`viaRelay` prop on `PairedRows` and
  `PairedList`), `src-app/App.tsx` (load `relay_config`, pass `viaRelay`)
- Modify: `src-app/i18n.ts` (Thai and English keys `relay`, `relayAddr`,
  `relayPin`, `relaySave`, `relayClear`, `viaRelay`, and `invalid relay` in
  the error map)

**Interfaces:**

- Consumes: IPC `relay_config` → `{ addr: string; pin: string } | null`,
  `set_relay` with `{ relay: { addr, pin } | null }` (Task 2).
- Produces: `export function RelaySetting({ onChange }: { onChange: (on: boolean) => void })`.

- [ ] **Step 1: Write the failing tests:**

```text
RelaySetting loads saved addr and pin into the inputs
save calls set_relay { relay: { addr, pin } } and onChange(true)
clear calls set_relay { relay: null } and onChange(false)
"invalid relay" rejection shows the translated error with role="alert"
relay_config rejection leaves the form empty, no crash
PairedRows: offline device with viaRelay shows m.viaRelay and an enabled
  send button; without viaRelay the button stays disabled (as today)
```

- [ ] **Step 2: Run** `pnpm test -- RelaySetting` and expect failures.
- [ ] **Step 3: Implement** with the existing form components and patterns
      of the history settings.
- [ ] **Step 4: Run** `pnpm test` (coverage ≥ 95 %) and `pnpm lint`, expect
      pass. Close with `task-done-checked <plan> 7 9c1611d -- pnpm test`.

### Task 8: Run through the Go relay and record

**Files:**

- Create: `src-core/tests/relay_e2e.rs` (`#[ignore]`)
- Create: `docs/verification/PV-28.md`
- Modify: `docs/adr/0001-lan-tls-pairing.md` (PV-28 note: link header,
  both sides may dial)

**Interfaces:**

- Consumes: public `run_relay`, `RelayControl`, `RelayLinks`,
  `send_relay`, `send_image_relay`, `Identity`, `Peers`, `Relay`.

- [ ] **Step 1: Write** `through_go_relay` (`#[ignore]`): `go build` the
      `relay/` package into a temp dir, write an rcgen cert and key as PEM,
      start it with `-addr 127.0.0.1:<free port> -cert -key`, pair two
      identities in memory, run both supervisors, send a text and a 1 MiB
      image A→B and a text B→A, assert each arrives once; kill the relay.
- [ ] **Step 2: Run** `cargo test --manifest-path src-core/Cargo.toml --test relay_e2e -- --ignored`
      and expect pass; record the output.
- [ ] **Step 3: Write** `docs/verification/PV-28.md`: acceptance table
      (criterion, evidence, result), all gates from AGENTS.md with the real
      result lines, limits (no two real networks; loopback only; Windows only;
      no flow control: large images to slow receivers fail; relay sees sizes,
      timing and who talks; HELLO capped at 64 peers). Add the ADR note. Run
      `pnpm exec biome format --write` on both files and diff for
      whitespace-only changes.
- [ ] **Step 4: Run** `pnpm lint` and expect pass. Close with
      `task-done-checked <plan> 8 9c1611d -- cargo test --manifest-path src-core/Cargo.toml --test relay_e2e -- --ignored`.
