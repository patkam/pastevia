# PV-08 Authenticated Pairing Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Run the PV-07 WebSocket transport over mutually authenticated TLS 1.3 with pinned per-device certificates and a 12-digit pairing code, with tests that prove MITM and replay protection.

**Architecture:** `transport/tls.rs` owns identity, fingerprint, trust and the rustls configs (custom verifiers that pin a fingerprint and delegate the signature check to rustls). `transport/ws.rs` wraps `TcpStream` in `tokio-rustls` and runs tokio-tungstenite over it; no plaintext path remains. Pairing-mode connections return a `PairingLink` that cannot carry envelopes.

**Tech Stack:** Rust 2024, tokio 1, tokio-tungstenite 0.30, rustls 0.23 (ring), tokio-rustls 0.26, rcgen 0.14.

**Spec:** `docs/superpowers/specs/2026-11-27-pv-08-authenticated-pairing-design.md`

## Global Constraints

- No home-made cryptography: handshake, encryption, signatures and SHA-256 come from rustls and ring.
- TLS 1.3 only; no TLS 1.2, no 0-RTT (server `max_early_data_size = 0`, client early data off).
- Client authentication mandatory; end-entity certificate only; server name ignored, fixed `pastevia`.
- Exporter label `EXPORTER-pastevia-pair-v1`, no context, 8 bytes big-endian `u64`, code `% 10^12`, shown `dddd dddd dddd`.
- `TransportError` keeps fixed labels; `Insecure` is replaced by `Untrusted`. No key, fingerprint or text in any message.
- Crypto provider `ring`; no `aws-lc-rs` in the tree (`cargo tree -i aws-lc-rs` finds nothing).
- Nothing wired into Tauri, the watcher or the UI.
- No commits before /dev phase 7 (user rule); every Markdown file passes `pnpm exec biome check <file>` when written.
- Coverage ≥ 95 % lines for `src-core` (`cargo cov`).

## Review Focus

1. A certificate presented without its private key (copied cert) must fail — Task 1 `rejects_signature_from_other_key`.
2. A server rejecting the client must surface as `Untrusted` on the dialer, not a generic `Io` — Task 2 `dial_sees_untrusted_when_server_refuses`.
3. A client sending no certificate must be refused, not accepted as pairing — Task 2 `server_refuses_client_without_cert`.
4. A plaintext `ws://` client against a TLS listener must not crash the listener or deliver anything — Task 2 `plaintext_client_is_refused`.
5. Garbage bytes (recorded replay) on a fresh connection must end the handshake without panic — Task 3 `replayed_bytes_fail_handshake`.

---

### Task 1: TLS identity, trust and configs

**Files:**

- Modify: `src-core/Cargo.toml` (dependencies)
- Create: `src-core/src/transport/tls.rs` (with `#[cfg(test)] mod tests`)
- Modify: `src-core/src/transport.rs` (`mod tls; pub use tls::{...}`)

**Interfaces:**

- Produces:
  - `pub struct Identity` — `fn generate() -> Identity`, `fn fingerprint(&self) -> Fingerprint`
  - `#[derive(Clone, Copy, PartialEq, Eq, Hash)] pub struct Fingerprint(pub [u8; 32])`; `Debug` prints only `Fingerprint(..)`; `fn of(cert_der: &[u8]) -> Fingerprint`
  - `#[derive(Clone)] pub enum Trust { Pinned(Vec<Fingerprint>), Pairing }`
  - `pub struct Tls` — `fn new(identity: &Identity, trust: Trust) -> Tls`; `pub(crate) fn client(&self) -> Arc<rustls::ClientConfig>`; `pub(crate) fn server(&self) -> Arc<rustls::ServerConfig>`
  - `pub(crate) fn pairing_code(exporter: [u8; 8]) -> String` (Task 3 reads the 8 bytes with rustls `export_keying_material`)
  - `pub(crate) fn peer_fingerprint(certs: Option<&[CertificateDer<'_>]>) -> Option<Fingerprint>` (first certificate only)

- [ ] **Step 1: Add dependencies**

```toml
rustls = { version = "0.23", default-features = false, features = ["ring", "std"] }
tokio-rustls = { version = "0.26", default-features = false, features = ["ring"] }
rcgen = { version = "0.14", default-features = false, features = ["ring"] }
```

Run: `cargo tree -i aws-lc-rs` → "did not match any packages". If tokio-tungstenite or rcgen needs a feature for the build, adjust here only.

- [ ] **Step 2: Write failing tests in `tls.rs`**

```rust
#[test] fn fingerprint_is_sha256_of_der_and_differs() {
    let (a, b) = (Identity::generate(), Identity::generate());
    assert_eq!(a.fingerprint(), a.fingerprint());
    assert_ne!(a.fingerprint(), b.fingerprint());
    assert_eq!(format!("{:?}", a.fingerprint()), "Fingerprint(..)");
}
#[test] fn pairing_code_is_12_digits_in_groups() {
    assert_eq!(pairing_code([0; 8]), "0000 0000 0000");
    assert_eq!(pairing_code(1_234_567_890_123u64.to_be_bytes()), "2345 6789 0123");
    assert_eq!(pairing_code(u64::MAX.to_be_bytes()), "0737 0955 1615"); // u64::MAX % 10^12
}
#[test] fn pinned_verifier_accepts_only_listed() { /* verify_server_cert / verify_client_cert
    with a's cert under Pinned(vec![a.fp]) → Ok; b's cert → Err; Pairing → Ok for both */ }
#[test] fn verifier_refuses_intermediates() { /* non-empty intermediates → Err */ }
#[test] fn rejects_signature_from_other_key() { /* verify_tls13_signature over a message
    signed by b's key but presented with a's cert → Err; tls12 check → Err always */ }
#[test] fn configs_are_tls13_only_without_early_data() {
    let t = Tls::new(&Identity::generate(), Trust::Pairing);
    assert_eq!(t.server().max_early_data_size, 0);
    assert!(!t.client().enable_early_data);
    // versions: build a ClientConfig limited to TLS 1.2 in Task 2's test instead
}
```

Build signatures for the signature test with ring's `EcdsaKeyPair` (ECDSA_P256_SHA256_ASN1_SIGNING) from `b`'s key DER; wrap in `DigitallySignedStruct::new(SignatureScheme::ECDSA_NISTP256_SHA256, sig)`.

- [ ] **Step 3: Run** `cargo test --lib transport::tls` → FAIL (types missing).

- [ ] **Step 4: Implement `tls.rs`**

- `Identity::generate`: `rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)` + `CertificateParams::new(vec!["pastevia".into()])` → `self_signed`; store `CertificateDer<'static>` and `PrivatePkcs8KeyDer<'static>`.
- `Fingerprint::of`: `ring::digest::digest(&SHA256, der)`.
- One `struct Verifier { trust: Trust, algs: WebPkiSupportedAlgorithms }` implementing both `ServerCertVerifier` and `ClientCertVerifier` (`client_auth_mandatory` true, `root_hint_subjects` empty). Cert check: intermediates empty, then `Pinned` → listed, `Pairing` → ok; mismatch → `rustls::Error::InvalidCertificate(CertificateError::ApplicationVerificationFailure)`. TLS 1.2 methods → `Err(PeerIncompatible(..))`. TLS 1.3 → `rustls::crypto::verify_tls13_signature(msg, cert, dss, &algs)` with `ring::default_provider().signature_verification_algorithms`.
- Configs: `ClientConfig::builder_with_provider(ring provider).with_protocol_versions(&[&TLS13])`, `.dangerous().with_custom_certificate_verifier(verifier)`, `.with_client_auth_cert(...)`; server mirror with `with_client_cert_verifier`. Set `max_early_data_size = 0` explicitly.
- `pairing_code`: `let n = u64::from_be_bytes(b) % 1_000_000_000_000; let s = format!("{n:012}");` then group by 4 with spaces.

- [ ] **Step 5: Run** `cargo test --lib transport::tls` → all pass. `cargo clippy --all-targets -- -D warnings` clean.

### Task 2: WebSocket over TLS, `Untrusted`, PV-07 tests migrated

**Files:**

- Modify: `src-core/src/transport.rs` (`Insecure` → `Untrusted`, label `"untrusted peer"`; re-exports)
- Modify: `src-core/src/transport/ws.rs` (code and tests)

**Interfaces:**

- Consumes: Task 1 `Identity`, `Trust`, `Tls`, `Fingerprint`, `peer_fingerprint`.
- Produces:
  - `pub async fn dial(addr: SocketAddr, own_id: &str, tls: &Tls, cfg: &Config) -> Result<WsLink, TransportError>`
  - `Listener::bind(addr: SocketAddr, tls: &Tls) -> Result<Listener, TransportError>`, `local_addr()`, `accept(&self, own_id: &str, cfg: &Config) -> Result<WsLink, TransportError>`
  - `WsLink::peer_fingerprint(&self) -> Fingerprint`
  - `WsLink` holds `WebSocketStream<tokio_rustls::TlsStream<TcpStream>>`.

- [ ] **Step 1: Migrate existing ws tests** to a helper `fn pair() -> (Tls, Tls, Identity, Identity)` where each side pins the other; replace `rejects_non_loopback` by the tests below. `raw_client` becomes a TLS client with a pinned identity.

- [ ] **Step 2: Write failing tests**

```rust
#[tokio::test] async fn pinned_client_refuses_other_server()        // dial → Err(Untrusted)
#[tokio::test] async fn server_refuses_unknown_client_cert()        // accept → Err(Untrusted)
#[tokio::test] async fn dial_sees_untrusted_when_server_refuses()   // dial (or first recv) → Err(Untrusted)
#[tokio::test] async fn server_refuses_client_without_cert()        // rustls client with_no_client_auth → accept Err(Untrusted)
#[tokio::test] async fn plaintext_client_is_refused()               // tokio_tungstenite::client_async ws:// → accept Err, no panic
#[tokio::test] async fn tls12_client_is_refused()                   // client ClientConfig with_protocol_versions(&[&TLS12]) → handshake Err
#[tokio::test] async fn binds_lan_address()                         // Listener::bind("0.0.0.0:0") → Ok
#[tokio::test] async fn link_reports_peer_fingerprint()             // both sides see the other's fingerprint
```

- [ ] **Step 3: Run** `cargo test --lib transport::ws` → FAIL.

- [ ] **Step 4: Implement** in `ws.rs`: `TlsConnector::from(tls.client())` with `ServerName::try_from("pastevia")`, `TlsAcceptor::from(tls.server())`; WebSocket URL `wss://pastevia/`; whole dial/accept under `connect_timeout`. Error map: `io::Error` whose `get_ref()` downcasts to `rustls::Error::InvalidCertificate(_)` or `NoCertificatesPresented`, or `AlertReceived(BadCertificate | CertificateRequired | UnknownCA)`, → `Untrusted`; the same check inside `map_err` for tungstenite `Io` errors during the WebSocket handshake. Remove `loopback_only`.

- [ ] **Step 5: Run** `cargo test --lib transport` → all pass (PV-07 lifecycle and round trip included); clippy clean.

### Task 3: Pairing links, MITM and replay evidence

**Files:**

- Modify: `src-core/src/transport/ws.rs`
- Modify: `src-core/src/transport.rs` (re-export `PairingLink`, `dial_pairing`)

**Interfaces:**

- Consumes: Task 1 `pairing_code`, `peer_fingerprint`; Task 2 TLS dial/accept internals.
- Produces:
  - `pub struct PairingLink` — `fn pairing_code(&self) -> &str`, `fn peer_fingerprint(&self) -> Fingerprint`; no `Link` impl.
  - `pub async fn dial_pairing(addr: SocketAddr, identity: &Identity, cfg: &Config) -> Result<PairingLink, TransportError>`
  - `Listener::accept_pairing(&self, cfg: &Config) -> Result<PairingLink, TransportError>` — needs the listener's identity; `Listener::bind_pairing(addr, identity: &Identity)` builds `Tls::new(identity, Trust::Pairing)`.
  - Pairing links stop after TLS (no WebSocket); they hold the `TlsStream` so PV-09 can add messages.

- [ ] **Step 1: Write failing tests**

```rust
#[tokio::test] async fn honest_pair_sees_same_code()   // codes equal, 14 chars, each sees other's fingerprint
#[tokio::test] async fn mitm_proxy_gets_different_codes() {
    // M = listener bind_pairing(m_id) + dial_pairing(b_addr, m_id); A dials M, M dials B.
    // assert exporter bytes A≠B (compare raw 8-byte exporter via a test-only accessor),
    // and A sees M's fingerprint, not B's.
}
#[tokio::test] async fn replayed_bytes_fail_handshake() {
    // TCP proxy in front of a pinned Listener records all client→server bytes of one
    // full session (dial + one clipboard.sync round trip); then a fresh TcpStream
    // writes the recording to the listener: accept → Err, receiver channel stays empty.
}
```

- [ ] **Step 2: Run** → FAIL. **Step 3: Implement** `PairingLink`, `dial_pairing`, `bind_pairing`, `accept_pairing`; code computed once after the handshake via `export_keying_material(&mut [0; 8], b"EXPORTER-pastevia-pair-v1", None)`. **Step 4: Run** `cargo test --lib transport` → pass.

### Task 4: ADR, verification record, gates

**Files:**

- Create: `docs/adr/0001-lan-tls-pairing.md`
- Create: `docs/verification/PV-08.md`

- [ ] **Step 1: Write ADR**: context (NFR-01, threat model from Notion page 04: untrusted LAN device, pairing MITM, replay, poisoning, hostile data, lost device, log leak, DoS — each with the control and the owning task PV-08/PV-09/sync engine), options (rustls+pinning, Noise XX/snow, web PKI, SPAKE2, commit-then-reveal), decision, the 12-digit margin and its dependence on the 5 s handshake deadline, required before users (OS key store, pairing rate limit and request lifetime, user confirmation on both sides, device-id ↔ certificate binding, revoke — PV-09), consequences. Biome check.
- [ ] **Step 2: Run all gates** from AGENTS.md: `pnpm lint`, `pnpm test`, `pnpm build`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo cov`; plus `cargo tree -i aws-lc-rs`.
- [ ] **Step 3: Write `PV-08.md`** in the PV-07 format: what was built, acceptance table (criterion → test names), gates with numbers read from output, known limits (in-memory identity, no pair messages, `run_sender` retries on `Untrusted`, no device-id binding, no dedup window, Windows only). Biome check.
