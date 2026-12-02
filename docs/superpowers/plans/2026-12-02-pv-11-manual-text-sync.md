# PV-11 Manual Text Sync Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Send the text box to one paired device found by mDNS, with a correct ACK or a fixed error, and show incoming texts with a copy button.

**Architecture:** A new portable `sync.rs` holds the one-shot send over any `Link`, the in-memory inbox and the accept loop. `commands.rs` picks the target and the app wires a pinned `Listener` at start-up plus two Tauri commands. The UI adds a send button per paired device and an incoming section that polls.

**Tech Stack:** Rust (tokio, tokio-tungstenite, rustls), Tauri v2, React + TypeScript, Vitest, Biome.

**Spec:** `docs/superpowers/specs/2026-12-02-pv-11-manual-text-sync-design.md`

## Global Constraints

- 64 KiB text limit: `protocol::MAX_TEXT_BYTES` (65 536 bytes); 65 537 is refused.
- Inbox capacity 10, memory only, newest first; receiving never writes the clipboard.
- Send targets are mDNS entries only (`Device.manual == false`).
- Error labels (fixed English, exact): `invalid device id`, `device not paired`, `device offline`, `device not trusted`, `text exceeds 64 KiB`, `no reply from device`, `send failed`, `receiver unavailable`.
- No clipboard text in any log, error or `Debug`.
- Capability grants no `core:` permission; new permissions `allow-send-text`, `allow-list-incoming` only.
- Coverage ≥ 95 % lines for `pnpm test` and `cargo cov`; `lib.rs` is excluded from `cargo cov`, so logic stays out of it.
- No commits until phase 7 (`/dev` rule): each task ends with its tests run and read, not a commit.

## Review Focus

1. An mDNS id that resolves to a different paired device: link refused with `device not trusted`, nothing sent. Test in Task 2.
2. The receiver closes after the sync frame but before the ACK: `no reply from device`, never `device offline`. Test in Task 1.
3. Text of exactly 65 536 bytes is delivered; 65 537 bytes is refused before any frame. Test in Task 1.
4. The sender is revoked while its link is open: the receiver's inbox does not get the text. Test in Task 2.
5. CRLF and multi-line text keep their line breaks on screen and in the copy. Test in Task 4.

---

### Task 1: One-shot send, error labels, inbox

**Files:**

- Create: `src-core/src/sync.rs`
- Modify: `src-core/src/lib.rs` (add `pub mod sync;` only)
- Modify: `src-core/src/transport.rs` test module: make `MockLink`, `Peer`, `pair`, `from`, `ID`, `PEER` `pub(crate)` and the module `pub(crate) mod tests` so `sync.rs` tests reuse them.

**Interfaces:**

- Consumes: `transport::{Link, Config, TransportError, greet}`, `protocol::{Body, Envelope, Reason, MAX_TEXT_BYTES}`.
- Produces:
  - `pub struct SendError { pub sent: bool, pub error: TransportError }` (`Debug, Clone, Copy, PartialEq, Eq`)
  - `pub async fn send_once<L: Link>(link: &mut L, own_id: &str, text: String, cfg: &Config) -> Result<(), SendError>`
  - `pub fn label(e: SendError) -> &'static str`
  - `pub const INBOX_CAP: usize = 10;`
  - `#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)] pub struct Incoming { pub id: u64, pub from: String, pub text: String }` (Debug must not print `text`: hand-write `Debug` showing its length, like `protocol::Body`)
  - `pub struct Inbox` with `pub fn new(cap: usize) -> Self`, `pub fn push(&self, from: String, text: String)`, `pub fn list(&self) -> Vec<Incoming>`

- [ ] **Step 1: Write the failing tests in `sync.rs` (`#[cfg(test)] mod tests`, mock link from `transport::tests`)**

```text
#[tokio::test(start_paused = true)]
async fn ack_with_same_id_is_success() // peer.greet(); sync = peer.next(); peer.reply(Body::Ack { message_id: sync.message_id }); send_once → Ok(())
#[tokio::test(start_paused = true)]
async fn samples_and_url_arrive_unchanged() // for SAMPLES + "https://example.com/a?b=c&d=ไทย": the ClipboardSync text equals the input
#[tokio::test(start_paused = true)]
async fn reject_with_same_id_is_rejected() // Reject{message_id: Some(id), reason: Reason::TooLarge} → Err(SendError{sent: true, error: Rejected(TooLarge)})
#[tokio::test(start_paused = true)]
async fn ack_for_other_id_is_unexpected() // → Err(SendError{sent: true, error: Unexpected})
#[tokio::test(start_paused = true)]
async fn silence_after_sync_is_timeout() // no reply → Err(SendError{sent: true, error: Timeout})
#[tokio::test(start_paused = true)]
async fn close_after_sync_is_sent_closed() // drop peer after reading sync → Err(SendError{sent: true, error: Closed})
#[tokio::test(start_paused = true)]
async fn silence_in_greet_is_not_sent() // peer never answers hello → Err(SendError{sent: false, error: Timeout})
#[tokio::test]
async fn limit_is_checked_before_any_frame() // "a".repeat(65537) → Err(SendError{sent:false, error: Rejected(TooLarge)}) and peer received nothing; "a".repeat(65536) with ACK → Ok(())
#[test]
fn labels() // (false, Io|Timeout|Closed) → "device offline"; (true, Timeout|Closed|Io) → "no reply from device"; (_, Untrusted) → "device not trusted"; (_, Rejected(TooLarge)) → "text exceeds 64 KiB"; (true, Unexpected), (true, Rejected(Malformed)) → "send failed"
#[test]
fn inbox_keeps_newest_ten_first() // push 11 → list().len()==10, list()[0].text=="10", oldest "0" gone, ids strictly decreasing
#[test]
fn incoming_debug_hides_text() // format!("{:?}", incoming) does not contain the text
```

- [ ] **Step 2: Run, expect failure** — `cd src-core; cargo test --lib sync::` → FAIL (`send_once` not found).

- [ ] **Step 3: Implement in `sync.rs`.** `send_once`: length check first; `greet` with `cfg.reply_timeout` (errors map to `sent: false`); send one `ClipboardSync` with `Uuid::new_v4()` (send error → `sent: false`); `timeout(cfg.reply_timeout, link.recv())` (all errors from here `sent: true`); match `Ack`/`Reject{message_id: Some(id)}` on the same id. Inbox: `Mutex<(u64, VecDeque<Incoming>)>`, poison-tolerant like `Outbox`.

- [ ] **Step 4: Run** — `cargo test --lib sync::` → all pass; `cargo test --lib transport::` → still pass.

### Task 2: Accept loop, send to address, target lookup

**Files:**

- Modify: `src-core/src/sync.rs`
- Modify: `src-core/src/commands.rs`

**Interfaces:**

- Consumes: Task 1; `transport::{Listener, Tls, Peers, Fingerprint, dial, run_receiver}`; `discovery::{Device, is_device_id}`.
- Produces:
  - `pub async fn serve(listener: Listener, own_id: String, peers: Peers, inbox: Arc<Inbox>, cfg: Config)` — never returns; accept errors are skipped; each link runs in its own task with an `mpsc::channel(1)` into `run_receiver` and a forwarder that pushes into `inbox`. Sender name: `peers.list()` entry for `link.peer_fingerprint()`, else the first 8 chars of its device id.
  - `pub async fn send_to(addr: SocketAddr, expected: Fingerprint, own_id: &str, tls: &Tls, text: String, cfg: &Config) -> Result<(), &'static str>` — `dial` error → `label(SendError{sent: false, error})`; `link.peer_fingerprint() != expected` → `"device not trusted"`; then `send_once` → `label`.
  - `commands::send_target(peers: &Peers, devices: &[Device], id: &str) -> Result<(Fingerprint, SocketAddr), String>`

- [ ] **Step 1: Write failing tests**

`commands.rs`:

```text
#[test] fn send_target_rules()
// "xyz" → Err("invalid device id"); unknown valid id → Err("device not paired");
// paired but absent from devices → Err("device offline");
// paired, present only as a manual entry → Err("device offline");
// paired with mDNS entry "10.0.0.2:47321" → Ok((fp, "10.0.0.2:47321".parse()))
```

`sync.rs` (real pinned TLS on `127.0.0.1:0`, peers from `Peers::load(temp)` + `add`, Listener from `Listener::bind`):

```text
#[tokio::test] async fn serve_delivers_samples_with_sender_name() // each SAMPLES entry + the URL via send_to → Ok(()); inbox.list()[0] == {from: "PC-A", text}
#[tokio::test] async fn closed_port_is_offline() // bind then drop a listener; send_to that addr → Err("device offline")
#[tokio::test] async fn other_paired_device_is_not_trusted() // server is paired device B, expected = C's fingerprint → Err("device not trusted"); inbox empty
#[tokio::test] async fn serve_survives_a_refused_handshake() // an unpinned client dials first and fails; a pinned send after it → Ok(())
#[tokio::test] async fn revoked_sender_text_is_not_kept() // receiver revokes A before A sends → send_to Err(_) and inbox empty
```

- [ ] **Step 2: Run, expect failure** — `cargo test --lib sync:: commands::` → FAIL (`serve`, `send_to`, `send_target` not found).

- [ ] **Step 3: Implement** `serve`, `send_to` in `sync.rs` and `send_target` in `commands.rs` with the signatures above.

- [ ] **Step 4: Run** — `cargo test --lib` → all pass.

### Task 3: Tauri wiring and IPC allowlist

**Files:**

- Modify: `src-core/src/lib.rs`, `src-core/build.rs`, `src-core/capabilities/default.json`, `src-core/src/commands.rs` (capability test list)
- Generated: `src-core/permissions/autogenerated/send_text.toml`, `list_incoming.toml` (by `tauri_build`)

**Interfaces:**

- Consumes: Tasks 1–2; `discovery::DEFAULT_PORT` (47321).
- Produces (IPC): `send_text(id: String, text: String) -> Result<(), String>`; `list_incoming() -> Result<Vec<Incoming>, String>` (JSON `{ id: number, from: string, text: string }[]`).

- [ ] **Step 1: Extend `capability_grants_only_app_commands`** with `"send-text"` and `"list-incoming"`. Run `cargo test --lib capability` → FAIL.

- [ ] **Step 2: Implement.** `build.rs` lists `send_text`, `list_incoming`; capability adds `allow-send-text`, `allow-list-incoming`. In `setup`: `app.manage(Arc::new(Inbox::new(INBOX_CAP)))`; when trust is `Ok`, `tauri::async_runtime::block_on(Listener::bind(0.0.0.0:47321, &Tls::pinned(&identity, peers.clone())))`; on success `tauri::async_runtime::spawn(serve(...))` and `Receiver(Ok(()))`, otherwise (bind error or no trust) `Receiver(Err("receiver unavailable"))`. `send_text`: `trusted(&trust)?`, `commands::send_target(&t.peers, &commands::list_from(&discovery.list), &id)?`, then `sync::send_to(addr, fp, &t.identity.device_id(), &Tls::pinned(&t.identity, t.peers.clone()), text, &Config::default()).await.map_err(str::to_owned)`. `list_incoming`: `receiver.0.clone().map(|()| inbox.list())`.

- [ ] **Step 3: Run** — `cargo test --lib` → pass; `cargo clippy --all-targets -- -D warnings` → no warnings; `pnpm build` → succeeds.

### Task 4: UI — send button and incoming section

**Files:**

- Create: `src-app/Incoming.tsx`
- Modify: `src-app/Pairing.tsx` (`PairedList` props), `src-app/App.tsx`, `src-app/App.test.tsx`

**Interfaces:**

- Consumes: Task 3 IPC.
- Produces: `PairedList({ pairing, online, canSend, onSend }: { pairing: Pairing; online: Set<string>; canSend: boolean; onSend: (id: string) => void })`; `IncomingList()` component.

Thai copy (exact): button "ส่ง", aria-label `ส่งไปยัง ${name}`; success status "ส่งแล้ว"; section heading "ข้อความเข้า"; empty "ยังไม่มีข้อความเข้า"; copy button "คัดลอก", aria-label `คัดลอกข้อความจาก ${from}`, success status "คัดลอกแล้ว". Error text added to `ERROR_TEXT`: `device offline` → "อุปกรณ์ออฟไลน์หรือไม่พบในเครือข่าย", `no reply from device` → "อุปกรณ์ไม่ตอบรับ ไม่แน่ใจว่าได้รับข้อความหรือไม่", `device not trusted` → "อุปกรณ์ไม่น่าเชื่อถือ ไม่ได้ส่ง", `device not paired` → "อุปกรณ์นี้ไม่ได้จับคู่แล้ว", `invalid device id` → "รหัสอุปกรณ์ไม่ถูกต้อง", `send failed` → "ส่งไม่สำเร็จ"; `receiver unavailable` → "รับข้อความเข้าไม่ได้".

- [ ] **Step 1: Write failing tests in `App.test.tsx`** (default handler `list_incoming: () => []`):

```text
it("enables send only for a paired device found by mDNS with text") // paired ID in list_devices (manual:false) → button enabled after typing; manual-only or no text → disabled
it("sends the text box to the picked device") // click → invoke("send_text", { id: ID, text: "สวัสดี\nhttps://x.y" }); status "ส่งแล้ว"
it.each([["device offline", "อุปกรณ์ออฟไลน์หรือไม่พบในเครือข่าย"], ["no reply from device", "อุปกรณ์ไม่ตอบรับ ไม่แน่ใจว่าได้รับข้อความหรือไม่"], ["device not trusted", "อุปกรณ์ไม่น่าเชื่อถือ ไม่ได้ส่ง"], ["something else", "ส่งไม่สำเร็จ"]])("shows %s in Thai") // alert text
it("lists incoming texts and copies one") // list_incoming → [{id:1, from:"PC-2", text:"a\r\nb"}]; text visible with line break kept; click copy → invoke("write_clipboard", { text: "a\r\nb" }); status "คัดลอกแล้ว"
it("shows the empty incoming state") // "ยังไม่มีข้อความเข้า"
it("shows the receiver error once") // list_incoming rejects "receiver unavailable" → one alert "รับข้อความเข้าไม่ได้"
```

- [ ] **Step 2: Run** — `pnpm test` → the new tests FAIL.

- [ ] **Step 3: Implement.** `App` computes `online = new Set(devices.filter(d => !d.manual).map(d => d.id))` and `send(id)` via the existing `run()`; `PairedList` renders the send button before the revoke button. `IncomingList` polls `list_incoming` every 2000 ms (keeps last list on failure; first error shown as alert) and renders text with `whitespace-pre-wrap`.

- [ ] **Step 4: Run** — `pnpm test` → all pass, coverage ≥ 95 %; `pnpm lint` → clean.

### Task 5: Verification record and gates

**Files:**

- Create: `docs/verification/PV-11.md`

- [ ] **Step 1: Run every gate and keep the real output lines**: `pnpm lint`, `pnpm test`, `pnpm build`, and in `src-core`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo cov`.

- [ ] **Step 2: Write `PV-11.md`** in the PV-10 layout: acceptance table (criterion → test names → result), gate table (command → result line read from output), limits (no two-device LAN test, Windows Firewall prompt for 47321 untested, mDNS across machines untested, no replay window, no history), files changed.

- [ ] **Step 3: Format and check** — `pnpm exec biome format --write docs/verification/PV-11.md`, diff shows whitespace only; `pnpm lint` → clean.
