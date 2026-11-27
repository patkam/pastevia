# PV-09 Device Trust and Pairing Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Persist the device identity in the Windows Credential Manager, keep a revocable list of paired devices, bind device ids to fingerprints, and pair two devices with a commit-then-reveal 6-digit code confirmed on both sides.

**Architecture:** A `SecretStore` trait hides the Credential Manager. A shared `Peers` list replaces the fixed pin list inside `Tls`, so verifiers and open `WsLink`s see revokes at once. A new `pairing` module runs a strict, straight-line message exchange over the PV-08 `PairingLink`, with a single-shot responder.

**Tech Stack:** Rust 2024, tokio, rustls 0.23.46 (ring), ring 0.17, serde/serde_json, windows-sys 0.61.

**Spec:** `docs/superpowers/specs/2026-11-27-pv-09-device-trust-design.md`

**BASE:** `5e8d882` (main). No commits before phase 7; each task is recorded as `BASE..working-tree`.

## Global Constraints

- No cryptography of our own: hashing is `ring::digest::SHA256`, randomness is `ring::rand::SystemRandom`, key checks are rustls `CertifiedKey::from_der`.
- No new crates. `windows-sys` gains the `Win32_Security_Credentials` feature only.
- Errors carry fixed labels only; no key, code, nonce, binding, name or clipboard text in `Debug`, `Display` or logs.
- A stored identity that cannot be read is an error; never generate a replacement silently.
- Coverage: `cargo cov` at least 95 % lines; `src/keystore/credential.rs` joins the OS-only exclusion list in `.cargo/config.toml`.
- Windows only; do not claim macOS, iOS or Linux results.
- Gates after every task: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (run from `src-core`).

## Review Focus

1. A `peers.json` edited by hand (bad fingerprint length, empty or 65-char name, extra field) must be refused on load, not read as an empty list (Task 3: `load_refuses_invalid_entries`).
2. A pairing peer that sends a valid frame header with a body that is not JSON, or JSON with an extra field, must end the pairing with `Protocol`, not hang until the 60 s timeout (Task 5: `garbage_body_is_protocol`, `unknown_field_is_protocol`).
3. A peer that closes the TCP connection in the middle of a frame must end the pairing promptly with a transport error (Task 5: `truncated_frame_ends_pairing`).
4. A revoke made while a link is blocked in `recv` must refuse the next envelope that arrives (Task 4: `revoke_refuses_next_received_envelope`).
5. Calling `load_or_create` twice on a store that failed to save must not hand out two different identities as if both were stored (Task 1: `save_failure_is_an_error`).

---

### Task 1: Persistent identity and derived device id

**Files:**

- Create: `src/keystore.rs`
- Modify: `src/transport/tls.rs` (`Identity`, `Fingerprint`)
- Modify: `src/lib.rs` (add `pub mod keystore;`)

**Interfaces:**

- Produces:
  - `pub trait SecretStore { fn load(&self) -> Result<Option<Vec<u8>>, StoreError>; fn save(&self, secret: &[u8]) -> Result<(), StoreError>; }`
  - `pub enum StoreError { Io, Corrupt }` with `Display` `"key store unavailable"` / `"stored identity is corrupt"`, `std::error::Error`.
  - `#[cfg(test)] pub(crate) struct MemoryStore` (`Mutex<Option<Vec<u8>>>` plus a `fail_save: bool`).
  - `pub fn load_or_create(store: &dyn SecretStore) -> Result<Identity, StoreError>`
  - `Identity::to_bytes(&self) -> Vec<u8>` and `Identity::from_bytes(&[u8]) -> Result<Identity, StoreError>`: `u16` BE cert length, cert DER, `u16` BE key length, PKCS#8 key; trailing bytes are `Corrupt`; key must match the certificate (`CertifiedKey::from_der` with the ring provider).
  - `Fingerprint::device_id(&self) -> String`: lowercase hex of bytes `0..16`.
  - `Identity::device_id(&self) -> String`.

- [ ] **Step 1: Write the failing tests** in `src/keystore.rs`:
  - `creates_then_reloads_same_identity`: empty `MemoryStore` → `load_or_create` twice → equal fingerprints; store holds `to_bytes()` of it.
  - `corrupt_bytes_are_refused`: store holds `[0, 5, 1, 2]` → `Err(StoreError::Corrupt)`, store unchanged.
  - `mismatched_key_is_refused`: blob of identity A's cert with identity B's key → `Err(Corrupt)`.
  - `trailing_bytes_are_refused`: valid blob plus one byte → `Err(Corrupt)`.
  - `save_failure_is_an_error`: `fail_save: true` → `Err(StoreError::Io)`.
  - in `tls.rs` tests, `device_id_is_32_hex_and_differs`: `discovery::is_device_id(&a.device_id())`, `a.device_id() != b.device_id()`, `a.device_id() == a.fingerprint().device_id()`.
- [ ] **Step 2: Run** `cargo test keystore` and `cargo test device_id`. Expected: compile errors (missing items).
- [ ] **Step 3: Implement** the interfaces above. `Identity` gets a `#[cfg(test)]`-free private constructor used by `from_bytes`.
- [ ] **Step 4: Run** `cargo test --lib`. Expected: all pass; last line `test result: ok.`
- [ ] **Step 5: Record** in the ledger: task 1, `BASE..working-tree`, the quoted last line.

### Task 2: Windows Credential Manager store

**Files:**

- Create: `src/keystore/credential.rs` (declared `#[cfg(windows)] pub mod credential;` in `keystore.rs`)
- Modify: `Cargo.toml` (`windows-sys` feature `Win32_Security_Credentials`)
- Modify: `.cargo/config.toml` (add `|keystore.credential\.rs$` to the `cov` ignore regex and to its comment)

**Interfaces:**

- Consumes: `SecretStore`, `StoreError` (Task 1).
- Produces: `pub struct CredentialStore { target: Vec<u16> }`, `CredentialStore::new(target: &str)`, `pub const IDENTITY_TARGET: &str = "pastevia/device-identity";`, `impl SecretStore for CredentialStore`.

- [ ] **Step 1: Write the ignored test** `credential_round_trip` (`#[ignore = "touches the real Windows Credential Manager"]`): target `"pastevia/test-identity"`; `load` is `Ok(None)`, `load_or_create` then `load_or_create` give the same fingerprint, then the test deletes the credential with `CredDeleteW` and asserts `load` is `Ok(None)` again.
- [ ] **Step 2: Run** `cargo test credential -- --ignored`. Expected: compile error.
- [ ] **Step 3: Implement** with `CredReadW` / `CredWriteW` (`CRED_TYPE_GENERIC`, `CRED_PERSIST_LOCAL_MACHINE`, blob from the slice) and `CredFree`. `ERROR_NOT_FOUND` on read is `Ok(None)`; any other failure is `StoreError::Io`. Each `unsafe` block gets a one-line `// SAFETY:` comment.
- [ ] **Step 4: Run** `cargo test credential -- --ignored` (real Windows run; quote the result) and `cargo test --lib`. Expected: both `ok`.
- [ ] **Step 5: Record** in the ledger.

### Task 3: Shared, persistent paired-device list in TLS

**Files:**

- Create: `src/transport/peers.rs`
- Modify: `src/transport.rs` (`mod peers; pub use peers::{Peer, Peers, PeersError};`)
- Modify: `src/transport/tls.rs` (`Trust::Pinned(Peers)`, `Tls::pinned(identity, peers: Peers)`)
- Modify: `src/transport/ws.rs` tests (`pinned_pair` builds `Peers`)

**Interfaces:**

- Consumes: `Fingerprint` (serde: derive `Serialize, Deserialize` on the `[u8; 32]` newtype).
- Produces:
  - `#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)] #[serde(deny_unknown_fields)] pub struct Peer { pub fingerprint: Fingerprint, pub name: String }`
  - `#[derive(Clone)] pub struct Peers` with `load(path: PathBuf) -> Result<Peers, PeersError>`, `add(&self, peer: Peer) -> Result<(), PeersError>`, `revoke(&self, fp: &Fingerprint) -> Result<bool, PeersError>`, `contains(&self, fp: &Fingerprint) -> bool`, `list(&self) -> Vec<Peer>`; `#[cfg(test)] Peers::in_memory(Vec<Peer>)` that never writes.
  - `pub enum PeersError { Io, Invalid }`.
  - `pub(crate) fn valid_name(&str) -> bool`: 1 to 64 `char`s.

- [ ] **Step 1: Write the failing tests** in `peers.rs`: `missing_file_is_empty`, `add_save_reload` (a tempdir under `std::env::temp_dir()` with a unique name), `repair_same_fingerprint_replaces_name` (still one entry), `revoke_removes_and_persists`, `load_refuses_invalid_entries` (bad JSON, 31-byte fingerprint, name `""`, 65-char name, extra field → each `Err(Invalid)`), `failed_write_leaves_memory_unchanged` (path inside a non-existent directory → `add` is `Err(Io)` and `contains` is false). In `ws.rs`: `revoke_refuses_next_handshake` (pinned pair connects once, server revokes client, second `dial` → `Untrusted`), `new_peer_connects_on_existing_listener` (listener built with empty `Peers`, then `add`, then `dial` succeeds).
- [ ] **Step 2: Run** `cargo test peers` and `cargo test revoke_refuses_next_handshake`. Expected: compile errors.
- [ ] **Step 3: Implement.** `Peers` = `Arc<RwLock<Vec<Peer>>>` plus `Option<PathBuf>`; each change builds the new list, writes `peers.json.tmp`, renames over the file, and only then swaps memory. The verifier's `Trust::Pinned` check calls `peers.contains`.
- [ ] **Step 4: Run** `cargo test --lib`. Expected: `ok`, including the existing PV-08 TLS tests on the new signature.
- [ ] **Step 5: Record** in the ledger.

### Task 4: Revoke and device-id checks on open links

**Files:**

- Modify: `src/transport/ws.rs` (`WsLink`, `Listener::accept`, `dial`)

**Interfaces:**

- Consumes: `Peers`, `Fingerprint::device_id` (Tasks 1, 3).
- Produces: `WsLink` holds a `Peers` clone taken from the `Tls` it was built with (`Tls` stores its `Option<Peers>`; pairing mode has none). No public signature changes.

- [ ] **Step 1: Write the failing tests** in `ws.rs`:
  - `revoke_makes_open_link_untrusted`: open pinned link, revoke peer, `send` → `Err(Untrusted)`.
  - `revoke_refuses_next_received_envelope`: receiver blocked in `recv`, revoke, peer sends a `ping` → `recv` returns `Err(Untrusted)`.
  - `envelope_with_other_device_id_is_untrusted`: peer sends `hello` with `origin_device_id` = some other valid id → `recv` → `Err(Untrusted)`; with `b.device_id()` → `Ok`.
  - Update `round_trip_over_tls` and other tests to use `a.device_id()` / `b.device_id()` instead of the `ID`/`PEER` constants where the link checks them.
- [ ] **Step 2: Run** `cargo test revoke_makes_open_link_untrusted`. Expected: FAIL (send succeeds).
- [ ] **Step 3: Implement.** In `send`, before writing, and in `recv`, after decoding: if `!peers.contains(&self.peer)` close the WebSocket (ignore close errors) and return `Untrusted`; in `recv`, `e.origin_device_id != self.peer.device_id()` → `Untrusted`.
- [ ] **Step 4: Run** `cargo test --lib`. Expected: `ok`.
- [ ] **Step 5: Record** in the ledger.

### Task 5: Pairing protocol

**Files:**

- Create: `src/transport/pairing.rs`
- Modify: `src/transport.rs` (`pub mod pairing;`)
- Modify: `src/transport/ws.rs` (`PairingLink` gives `pub(crate)` access to its `TlsStream`; `PairingListener::accept_one(self, cfg, lifetime) -> Result<PairingLink, PairError>` loops over failed handshakes, returns `Expired` after `lifetime`, and consumes `self` so the listener and its in-flight handshakes are dropped)

**Interfaces:**

- Consumes: `PairingLink::channel_binding`, `peer_fingerprint`, `dial_pairing`, `PairingListener`, `Identity`, `Peers`, `Peer`, `Config`, `TransportError`.
- Produces:
  - `pub const PAIR_ARM_LIFETIME: Duration = 120 s; pub const PAIR_TIMEOUT: Duration = 60 s; const MAX_PAIR_FRAME: usize = 1024;`
  - `#[derive(Clone, Copy, PartialEq, Eq)] pub struct Code(u32)` with `Display` `{:06}` and `Debug` `"Code(..)"`.
  - `#[allow(async_fn_in_trait)] pub trait Confirm { async fn confirm(&mut self, code: Code, peer_name: &str) -> bool; }`
  - `pub enum PairError { Transport(TransportError), Protocol, Rejected, Expired, Timeout, Store }` with fixed `Display` labels.
  - `pub async fn wait(addr: SocketAddr, identity: &Identity, name: &str, confirm: &mut impl Confirm, peers: &Peers, cfg: &Config) -> Result<Peer, PairError>`
  - `pub async fn connect(...)` same parameters, initiator side.
  - `fn commit(binding: &[u8; 32], n: &[u8; 32]) -> [u8; 32]` and `fn code(binding, ni, nr) -> Code` exactly as the spec (labels `pastevia-pair-commit-v1`, `pastevia-pair-code-v1`; first 8 bytes BE `u64` `% 1_000_000`).
  - Messages: `#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)] enum Msg { Hello { name, commit: [u8; 32] }, Nonce { name, nonce: [u8; 32] }, Reveal { nonce: [u8; 32] }, Confirm { accepted: bool } }`; a received `name` failing `valid_name` is `Protocol`.

- [ ] **Step 1: Write the failing tests** in `pairing.rs` (a scripted `Confirm` mock returns a set answer and records the code; loopback addresses):
  - `code_matches_fixed_vector`: zero binding and nonces → the value computed once from `ring` and pinned in the test; `format!("{}", Code(42)) == "000042"`; `format!("{:?}", Code(42)) == "Code(..)"`.
  - `honest_pair_pins_both`: `wait` and `connect` with accepting mocks → both `Ok`, both mocks saw the same code, each `Peers` contains the other's fingerprint with the other's name.
  - `one_reject_pins_neither`: responder rejects → both `Err(Rejected)`, both `Peers` empty (initiator rolled back).
  - `store_failure_sends_reject`: initiator `Peers` with a write that fails → initiator `Err(Store)`, responder `Err(Rejected)`, responder `Peers` empty.
  - `mitm_codes_differ`: man in the middle runs `wait` toward A and `connect` toward B with rejecting mocks; A's and B's codes differ (probability of a false failure 10^-6); nothing pinned.
  - C1 with a scripted raw peer over `dial_pairing`/`PairingListener`: `bad_reveal_is_protocol`, `second_hello_is_protocol` (R gets `hello` where it expects `reveal`), `second_nonce_is_protocol` (I gets `nonce` where it expects `confirm`; its mock saw exactly one code), `wrong_type_is_protocol`, `oversized_frame_is_protocol` (length 1025), `garbage_body_is_protocol`, `unknown_field_is_protocol`, `truncated_frame_ends_pairing` (header says 100, peer sends 10 bytes and closes → `Err(Transport(_))` within 1 s).
  - C2 `arming_expires` (`tokio::time::pause`, advance past 120 s → `Err(Expired)`).
  - C3 `second_client_gets_no_session`: two clients complete TLS; exactly one runs the exchange; the other's first read ends with an error and the responder's `Peers` holds only the winner.
  - `silent_peer_times_out`: TLS completes, peer sends nothing → `Err(Timeout)` after 60 s (paused time).
- [ ] **Step 2: Run** `cargo test pairing`. Expected: compile errors.
- [ ] **Step 3: Implement** both flows as straight-line code under one `timeout(PAIR_TIMEOUT, …)` that starts after TLS. Frame read: `read_exact` 2-byte length, refuse `> MAX_PAIR_FRAME`, `read_exact` body, `serde_json::from_slice`. Order for each side: own decision → if accepted, `peers.add` (failure: send `Confirm { accepted: false }`, return `Store`) → send `Confirm` → read peer `Confirm` → on `false` or error, `peers.revoke` what was added and return `Rejected` or the error.
- [ ] **Step 4: Run** `cargo test --lib`. Expected: `ok`.
- [ ] **Step 5: Record** in the ledger.

### Task 6: ADR amendment

**Files:**

- Modify: `docs/adr/0001-lan-tls-pairing.md`

- [ ] **Step 1: Edit** the ADR: status line adds "amended for PV-09, 2026-11-27"; threat-model rows for MITM during pairing, lost device, key theft and DoS name the PV-09 controls (single-shot arming, revoke via `Peers`, Credential Manager); a new section "PV-09 pairing protocol" with the five messages, the abort-before-reveal attack found in review, conditions C1 to C3, the rate-limit decision (single-shot arming, no failure counter) and the claim as checked ("≤ about 10^-6 per user-started attempt; every failed attempt shown to at least one user; k attempts give about k·10^-6"); the device id derived from the fingerprint.
- [ ] **Step 2: Run** `pnpm exec biome format --write docs/adr/0001-lan-tls-pairing.md`, then `git diff -w docs/adr/0001-lan-tls-pairing.md` shows only the intended edits.
- [ ] **Step 3: Run** `pnpm lint`. Expected: no errors.
- [ ] **Step 4: Record** in the ledger.

## Ledger

| Task | Range | Unit-test result (last line) |
| ---- | ----- | ---------------------------- |
