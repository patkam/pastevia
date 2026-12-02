# PV-10 Encrypted LAN Channel Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Prove on the wire that a sync link carries no plaintext, make the sender fail closed on an untrusted peer, and record PV-10 evidence.

**Architecture:** Two test-backed changes in the Rust core: `run_sender` returns `Untrusted` on the first identity failure; the `ws.rs` test proxy records both directions so a test can search the captured bytes. A verification file holds the evidence and a manual `pktmon` procedure.

**Tech Stack:** Rust, tokio, rustls (existing), cargo-llvm-cov, Biome for Markdown.

**Spec:** `docs/superpowers/specs/2026-12-02-pv-10-encrypted-lan-channel-design.md`

## Global Constraints

- No new dependency; no change to TLS settings; no UI or Tauri change.
- Only `TransportError::Untrusted` stops the sender; other errors keep the existing backoff.
- Coverage ≥ 95 % lines for `pnpm test` and `cargo cov`.
- Windows only; nothing claimed for macOS, iOS or Linux.
- No commits before the user says yes (phase 7).

## Review Focus

- An `Untrusted` that arrives mid-session (after a revoke, from `WsLink::send`/`recv`), not only at dial: the sender must stop too. Test in Task 1.
- An outbox entry must stay queued when the sender stops on `Untrusted` (no data loss). Asserted in Task 1.
- A capture search that cannot find anything would pass falsely: the test must first find the strings in a plaintext encoding. Task 2.
- Server-to-client bytes (the ACK names the message and the receiver's device id): must be captured too. Task 2.
- None further found.

---

### Task 1: Sender fails closed on `Untrusted`

**Files:**

- Modify: `src-core/src/transport.rs` (`run_sender` ~208-231, its doc comment; tests module)

**Interfaces:**

- Produces: `run_sender(...) -> TransportError` now returns `Untrusted` or `GaveUp`.

- [ ] **Step 1: Write the failing tests** in `transport.rs` tests, using the existing `Dialer`, `scripted`, `from`:

```rust
#[tokio::test(start_paused = true)]
async fn untrusted_dial_stops_at_once() {
    // Dialer whose dial returns Err(Untrusted): add a constructor or a
    // MockLink-free variant; one call only.
    let e = run_sender(|| async { Err::<MockLink, _>(TransportError::Untrusted) }, &o, ID, &cfg).await;
    assert_eq!(e, TransportError::Untrusted);
    // count of dial calls == 1; o.len() == 1
}

#[tokio::test(start_paused = true)]
async fn untrusted_mid_session_stops_at_once() {
    // link: greet ok, then recv yields Err(Untrusted) (push it via Peer.to_link)
    // assert result Untrusted, dialer.count() == 1, outbox still holds the entry
}
```

- [ ] **Step 2: Run** `cargo test --lib untrusted_` — expected: both FAIL (sender keeps dialling, ends `GaveUp`).
- [ ] **Step 3: Implement** in `run_sender`: keep the result of `session(...)`; if it is `Err(TransportError::Untrusted)`, return `TransportError::Untrusted` before the backoff. Treat a dial error the same way (it flows through `session` via `dialed?`). Update the doc comment: "Returns `Untrusted` at once when the peer is not trusted (fail closed); otherwise only `GaveUp`."
- [ ] **Step 4: Run** `cargo test --lib transport::tests` — expected: all pass, including `backoff_delays_then_gives_up` (dial `Io` still retries).
- [ ] **Step 5: Mutation check:** remove the early return, confirm both new tests fail, restore.

### Task 2: Wire capture shows no plaintext

**Files:**

- Modify: `src-core/src/transport/ws.rs` tests (`recording_proxy` ~791-812, new test after `replayed_bytes_fail_handshake`)

**Interfaces:**

- Consumes: `run_sender` from Task 1 (unchanged signature).
- Produces: `recording_proxy(to) -> (SocketAddr, Arc<Mutex<Vec<u8>>>, Arc<Mutex<Vec<u8>>>)` — client-sent bytes, server-sent bytes. `replayed_bytes_fail_handshake` uses the first.

- [ ] **Step 1: Write the failing test** `wire_carries_no_plaintext` (`multi_thread` flavour), built like `replayed_bytes_fail_handshake`: send `MARKER = "pv10-plaintext-marker"` through `run_sender` → proxy → `Listener` + `run_receiver`, wait until delivered and the outbox is empty, then:

```rust
let needles = [MARKER, "clipboard.sync", ida.as_str(), idb.as_str()];
// The search must work: a plaintext encoding holds every needle.
let plain = crate::protocol::encode(&Envelope { origin_device_id: ida.clone(), body: Body::ClipboardSync { text: MARKER.into() }, .. });
for n in needles { assert!(contains(&plain, n.as_bytes())); }
for (side, bytes) in [("client", &sent), ("server", &received)] {
    assert!(!bytes.is_empty());
    for n in needles { assert!(!contains(bytes, n.as_bytes()), "{n} in {side} bytes"); }
}
```

with a test helper `fn contains(h: &[u8], n: &[u8]) -> bool` (`h.windows(n.len()).any(|w| w == n)`). Use whatever `encode` returns in `protocol.rs` (check its signature).

- [ ] **Step 2: Run** `cargo test --lib wire_carries_no_plaintext` — expected: FAIL to compile until the proxy returns both logs.
- [ ] **Step 3: Implement** the proxy change: record the server→client copy into the second log instead of `tokio::io::copy`; update `replayed_bytes_fail_handshake` to the new tuple.
- [ ] **Step 4: Run** `cargo test --lib transport::ws` — expected: all pass.
- [ ] **Step 5: Sanity check of the guard:** temporarily assert a needle is _present_ in the captured bytes; it must fail. Restore.

### Task 3: Verification record and gates

**Files:**

- Create: `docs/verification/PV-10.md`
- Modify: `docs/adr/0001-lan-tls-pairing.md` (threat row "Untrusted device on the LAN connects": add "sender stops on `Untrusted` (PV-10)")

- [ ] **Step 1: Write `PV-10.md`** in the PV-09 format: what was built; acceptance table — packet capture → `wire_carries_no_plaintext` + manual `pktmon` (**not verified** until run); cert mismatch → `pinned_client_refuses_other_server`, `unknown_client_is_untrusted_on_both_sides`, `cert_without_its_key_is_refused`, `pinned_verifier_accepts_only_listed`, `server_refuses_client_without_cert`; fail closed → Task 1 tests; mutation checks done; gates with numbers read from output; limits (sync not wired so a real capture covers pairing on 47322 only; idle revoked link stays open until next send/receive; Windows only).
- [ ] **Step 2: Manual `pktmon` procedure** in `PV-10.md` (admin PowerShell, both devices; use ASCII device names):
      `pktmon filter add PV10 -p 47322`, `pktmon start --capture --pkt-size 0 --file-name C:\pv10.etl`, pair the devices from the app, `pktmon stop`, `pktmon etl2pcap C:\pv10.etl --out C:\pv10.pcapng`, `pktmon filter remove`. Check: in Wireshark, `tcp.port == 47322` shows only TLSv1.3 records after the ClientHello/ServerHello; searching the bytes for both device names and the six-digit code finds nothing. Result cell left as "not run".
- [ ] **Step 3: Format** `pnpm exec biome format --write` on `PV-10.md`, the ADR, the plan; diff: whitespace only.
- [ ] **Step 4: Gates** (record each result line): `pnpm lint`, `pnpm test`, `pnpm build`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo cov`.
