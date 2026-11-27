# PV-09 — Device trust and pairing (design)

## Intent

FR-03 and FR-06: two devices pair only when both users confirm the same
code, and a paired device can be revoked. PV-08 built mutually authenticated
TLS 1.3, pinned fingerprints and a pairing link that exposes a 32-byte
channel binding, and listed what must exist before pairing reaches users
(ADR 0001, "Required before pairing reaches users"). PV-09 builds that list
in the Rust core.

Acceptance (Notion PV-09):

- unpaired and mismatched devices are refused;
- revoke takes effect;
- real test results and limits are recorded.

## Scope decision

The user chose core only (option A). PV-09 adds no Tauri commands and no
React screen. The user's confirmation enters the core through a trait, and
tests drive it with a mock. A new task is needed for the pairing screen,
the device list, revoke in the UI, and wiring the identity store into the
app setup.

## Goals

- The device identity (certificate and private key) is stored in the
  Windows Credential Manager and loaded on later runs, behind a trait so
  tests use an in-memory mock.
- A persistent list of paired devices (`Peers`) that TLS verifiers and open
  links consult at use time, so revoke works without rebuilding listeners.
- A device's `originDeviceId` is derived from its certificate fingerprint,
  so the two cannot drift apart; envelopes on a normal link must carry the
  id derived from the peer's pinned fingerprint.
- The pairing protocol: fixed roles, a single-shot responder, a
  commit-then-reveal 6-digit code over the PV-08 channel binding, user
  confirmation on both devices, and fixed deadlines.
- ADR 0001 is amended with the attack found in review and the claim as
  checked; `docs/verification/PV-09.md` records evidence and limits.

## Non-goals

- Pairing UI, Tauri commands and IPC allowlist entries (new task).
- Wiring `Identity`/`Peers` into `lib.rs` setup, switching discovery to the
  fingerprint-derived device id, and choosing how the initiator learns the
  responder's pairing port (fixed port or mDNS TXT): new task, with the UI.
  The core API takes a socket address.
- macOS, iOS and Linux key stores. The trait leaves room; nothing else is
  built.
- Stopping `run_sender` from retrying after `Untrusted` (PV-08 limit,
  unchanged).
- Message-id duplicate window (sync engine).

## Anti-goals

- Any cryptography of our own beyond SHA-256 hashing of fixed-layout inputs
  through `ring`.
- Silently creating a new identity when the stored one cannot be read: that
  would break every existing pairing without telling anyone.
- Logging or putting into errors the code, nonces, binding, key or any
  clipboard text.

## Approaches

Three choices were laid out; the user took the recommendation for each.

1. Key store.
   - 1a (chosen): Windows Credential Manager through `CredWriteW`,
     `CredReadW` and `CredDeleteW` from the existing `windows-sys`
     dependency, behind a `SecretStore` trait. No new dependency; the
     project already calls Win32 directly in `watcher/win32.rs`.
   - 1b: the `keyring` crate. Cross-platform, but a new dependency that the
     Windows-only release does not need yet.
   - Declined: a DPAPI-encrypted file. ADR 0001 names the credential store.
2. Paired-device list and revoke.
   - 2a (chosen): a shared `Peers` value (`Arc<RwLock<…>>`) saved as
     `peers.json`. Verifiers read it at handshake time; `WsLink` checks it on
     every send and receive.
   - 2b: keep `Tls` immutable and rebuild configs and listeners on revoke,
     plus a link registry to close open links. More code, and no other user
     of a registry exists.
3. Pairing messages.
   - 3a (chosen): length-prefixed JSON frames directly on the pairing TLS
     stream, in a new module. `PairingLink` keeps having no envelope API.
   - 3b: WebSocket plus new `Envelope` bodies. It would mix pairing into the
     sync channel that PV-08 kept apart on purpose.

## Security review of the code (before design approval)

Two fresh reviewers were given the threat model and the protocol, not our
reasoning.

1. First draft (any number of pairing sessions, rate limit of 3 failures in
   10 minutes): **broken.** The responder sends its nonce before the
   attacker must reveal anything, so a man in the middle that already knows
   the initiator's code can open session after session to the responder,
   compute each code, and disconnect before the reveal until one matches.
   Those sessions show nothing to the user and were not counted by the
   rate limit. Roughly 200 to 500 tries per second, about 1 % success per
   pairing the users see. With both devices accepting incoming pairing, near
   certain success in one to two hours, invisible.
2. Revised design below: **holds with conditions.** No attack beats about
   10^-6 per pairing attempt the users start, and every failed attempt is
   visible to at least one user, provided conditions C1 to C3 hold. A
   repeated attempt gives the attacker another 10^-6; an interruption may
   look like a Wi-Fi glitch to the user.

Rate limit (builder-check decision): ADR 0001 asks for a rate limit and a
lifetime on pairing requests. The single-shot arming is that rate limit:
one attempt per user action, which is what bounds the attacker. A failure
counter across armings would add nothing to that bound and would hand a LAN
attacker a lockout switch, so none is built. The ADR is amended to say so.

The claim recorded in the ADR: a man in the middle succeeds with
probability at most about 10^-6 per user-started pairing attempt (one arming
plus one connect), and every failed attempt is shown to at least one user.

## Design

### Identity store

- `trait SecretStore { fn load(&self) -> Result<Option<Vec<u8>>, StoreError>;
  fn save(&self, secret: &[u8]) -> Result<(), StoreError>; }`.
- `CredentialStore` (Windows): one generic credential, target name
  `pastevia/device-identity`, `CRED_PERSIST_LOCAL_MACHINE`. The blob is the
  certificate DER and the PKCS#8 key, each preceded by a big-endian `u16`
  length. It is under the 2560-byte `CRED_MAX_CREDENTIAL_BLOB_SIZE` limit
  (about 400 + 140 bytes). A missing credential is `Ok(None)`.
- `MemoryStore` in tests.
- `Identity::load_or_create(&dyn SecretStore) -> Result<Identity, StoreError>`:
  `None` generates and saves; bytes that do not parse, or a key that does
  not match its certificate, are `StoreError::Corrupt`, and no new identity
  is made. The certificate must be stored, not regenerated: rcgen signs with
  a random ECDSA nonce, so a new certificate from the same key has a new
  fingerprint.
- The key never appears in `Debug` output or errors.

### Device id (builder-check decision)

- `Fingerprint::device_id()` = lowercase hex of the first 16 bytes of the
  fingerprint: 32 hex chars, which passes `discovery::is_device_id`.
  `Identity::device_id()` returns it for the local device.
- Why: the PV-05 `device-id` file is regenerated silently when missing or
  corrupt, while the certificate in the credential store survives. A stored
  id next to the pin would then mismatch and every link would fail with no
  explanation. Deriving the id removes the second source of truth, makes
  "one fingerprint, one id" true by construction (a 128-bit prefix), and
  removes the need for a `device_id` conflict rule.
- Switching discovery from the file to this id belongs to the wiring task.

### Paired devices (`Peers`)

- `Peer { fingerprint: Fingerprint, name: String }`; `name` is 1 to 64
  chars. The device id is `fingerprint.device_id()`.
- `Peers` is `Clone` (shared `Arc<RwLock<Vec<Peer>>>`) with a file path.
  - `load(path)`: a missing file is empty; malformed JSON or an invalid
    entry is an error (not an empty list).
  - `add(peer)`: the same fingerprint replaces its entry (re-pairing updates
    the name).
  - `revoke(fingerprint) -> bool`.
  - `contains(fingerprint) -> bool`.
  - Each change writes the whole file to a temporary file and renames it
    over `peers.json`. If the write fails the in-memory list is not changed.
- `peers.json` holds no secrets (fingerprints, ids, names), so it lives in
  app data, not the credential store.

### TLS and links

- `Tls::pinned(identity, peers: Peers)` replaces the `Vec<Fingerprint>`
  argument. `Trust::Pinned(Peers)`; the verifier asks `Peers` at handshake
  time, so a revoked device fails its next handshake and a newly paired one
  passes without a new listener.
- `WsLink` keeps a `Peers` clone. Before every `send` and after every
  `recv`, if its peer's fingerprint is no longer pinned it closes the
  WebSocket and returns `TransportError::Untrusted`. After `recv`, an
  envelope whose `origin_device_id` differs from
  `peer_fingerprint.device_id()` is `Untrusted` too. Because `greet` uses `recv`, the
  first `hello` is checked as well.

### Pairing protocol

Roles are fixed by the users: one device waits, the other connects.

- Responder: `pairing::wait(addr, identity, name, confirm, peers, cfg)`.
  It binds a `PairingListener` (this is "arming"), takes the first
  connection whose TLS handshake succeeds, then drops the listener, which
  aborts every other in-flight handshake. Failed handshakes do not use up
  the arming. If no handshake succeeds within `PAIR_ARM_LIFETIME` (2
  minutes) it returns `PairError::Expired`, which the future UI must show as
  a failed pairing (condition C2). A device that is not waiting has no
  pairing listener at all.
- Initiator: `pairing::connect(addr, identity, name, confirm, peers, cfg)`
  dials once with `dial_pairing`. Any failure is returned; no retry.
- `name` is the local display name. Device ids are not sent: each side
  derives the peer's id from the fingerprint TLS proved.
- After TLS, the whole exchange including both users' decisions must finish
  within `PAIR_TIMEOUT` (60 s), or `PairError::Timeout`.

Messages, each a big-endian `u16` length (at most 1024) followed by JSON
with a `type` tag and `deny_unknown_fields`; 32-byte values are JSON arrays
of 32 numbers:

1. I → R `hello { name, commit }`, `commit =
   SHA-256("pastevia-pair-commit-v1" || B || Ni)`, `Ni` 32 bytes from the
   OS RNG (`ring::rand::SystemRandom`).
2. R → I `nonce { name, nonce: Nr }`.
3. I → R `reveal { nonce: Ni }`; R recomputes the commit; a mismatch is
   `PairError::Protocol`.
4. Both compute `code = u64::from_be_bytes(first 8 bytes of
   SHA-256("pastevia-pair-code-v1" || B || Ni || Nr)) % 1_000_000`, shown
   as 6 digits with leading zeros.
5. Each side calls `confirm.confirm(code, peer_name).await -> bool`. If
   its user accepted, it adds the peer to `Peers` (written to disk) before
   sending anything; if that write fails it sends `confirm { accepted:
   false }` and returns `PairError::Store`, so a local storage failure
   never leaves only the other side paired. It then sends `confirm {
   accepted }` and reads the peer's `confirm`. If either decision is
   `false`, or the peer's `confirm` never arrives, it revokes the peer it
   just added and returns `PairError::Rejected` (or the transport error).
   (Builder-check decision: write before confirm, roll back on failure.)

`B` is `PairingLink::channel_binding()`. Hash inputs are fixed-length after
their label, so the concatenation is unambiguous.

Conditions from the security review, each with a regression test:

- **C1, strict order.** Each step reads exactly one message of the expected
  type; anything else (a duplicate, a different type, a malformed frame, a
  frame over 1024 bytes) aborts with `PairError::Protocol`. I sends `reveal`
  only after it has received `nonce`; R reads `hello` and `reveal` once each.
  The code is straight-line, never a loop that dispatches on message type.
- **C2, expiry is a failure.** `wait` returns `Expired`, never `Ok` or a
  silent end.
- **C3, one winner.** Exactly one TLS-completed connection is used per
  arming; the listener is dropped before the protocol starts, so no second
  session can begin.

`PairError` has fixed labels only: `Transport(TransportError)`,
`Protocol`, `Rejected`, `Expired`, `Timeout`, `Store`. None carries data from the peer.

The confirmer is `trait Confirm { async fn confirm(&mut self, code: Code,
peer_name: &str) -> bool; }`. `Code` displays as six digits and its `Debug`
hides the value.

## Tests (all in `cargo test`, mocked store, loopback sockets)

- Identity: generate-and-save on empty store; the second load gives the same
  fingerprint; corrupt bytes and a mismatched key are `Corrupt` and nothing
  is saved. The real Credential Manager round trip is an `#[ignore]` test
  that writes and deletes its own test target name.
- Device id: derived id has 32 lowercase hex chars, passes
  `is_device_id`, and differs between two identities.
- Peers: add, re-pair same fingerprint, revoke, save and reload, malformed
  file refused, failed write leaves memory unchanged.
- Pairing storage: a failing `Peers` write on one side sends `confirm
  false`, and the other side ends with nothing pinned; a peer `confirm
  false` after a local add rolls the add back.
- Links: unpaired client and server refused (existing tests, new
  signature); revoke refuses the next handshake; revoke makes an open link's
  next `send` and `recv` return `Untrusted`; an envelope with another
  device's id is `Untrusted`; a newly added peer connects on an existing
  listener.
- Pairing: honest pair, both accept, both pinned with each other's id; one
  rejects, neither pinned; a man in the middle (two pairing sessions) shows
  different codes in practice and nothing is pinned when users reject;
  commit mismatch; C1 cases by a scripted raw peer (I receives a second
  `nonce` where it expects `confirm` → `Protocol`, and the code it showed
  came from the first `nonce`; R receives a second `hello` where it expects
  `reveal` → `Protocol`; wrong type; oversized frame; unknown field); C2
  expiry with paused time; C3 a second client that completes TLS gets no
  session; timeout after TLS; code formatting with leading zeros; code
  derivation against a fixed vector.

## Left to the builder

- Module layout (for example `transport/pairing.rs` and `identity.rs`),
  helper names, and whether `CredentialStore` lives next to
  `watcher/win32.rs` style code, as long as Win32 calls stay behind the
  trait.
- How `WsLink` closes on revoke (sending a close frame is enough).
- Error mapping details inside `CredentialStore` (any Win32 failure other
  than "not found" is `StoreError::Io`).

## Known limits to record

- No UI: pairing cannot be used by people until the new task lands.
- If one side receives the peer's `confirm` and pins, but the connection
  drops before the peer receives ours, only one side is paired. The user
  can revoke and pair again.
- An idle open link to a revoked device stays open until its next send or
  receive (at most one heartbeat interval plus reply timeout).
- An attacker can interrupt any pairing (denial of service); each
  interruption is visible.
- Windows only; the credential store test runs only on Windows.
