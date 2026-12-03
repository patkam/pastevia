# PV-14 Two-device Windows Testing Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Measure loopback send latency, add the missing real-network
disconnect and simultaneous-send tests, guard against print macros in
product code, and write the PV-14 test report.

**Architecture:** Test-only Rust changes in `src-core/src/sync.rs`
(`net_tests`) and `src-core/src/lib.rs` (a new test module), plus
`docs/verification/PV-14.md`. No product code changes.

**Tech Stack:** Rust, tokio, the existing `send_to` / `serve` / `Tls::pinned`
stack.

**Spec:** `docs/superpowers/specs/2026-12-03-pv-14-two-device-testing-design.md`

## Global Constraints

- Only one Windows PC: no two-device, LAN or firewall result is claimed; those
  rows read **not verified**.
- Latency text is 1024 bytes; target p95 < 500 ms (NFR-02); the figure is
  labelled loopback.
- No commits until phase 7 of `/dev` (user's yes).
- Coverage stays ≥ 95 % lines (`cargo cov`, `pnpm test`).

## Review Focus

- Latency test flakes under `cargo cov` (instrumented, slower): the 500 ms
  bound must still hold; Task 1 runs it under `cargo cov` too.
- Rebinding the same port right after `serve` is aborted may fail on Windows
  (`AddrInUse`): Task 2 records that as a finding, never retries it away.
- The print guard cuts each file at its first `#[cfg(test)]`, so non-test code
  after an early test-only helper is not scanned: Task 3 marks it as a
  `shortcut:` comment and the report lists it.
- Both sides dialing at once may deadlock if `serve` handled one link at a
  time: Task 2's join test runs under a 10 s timeout so a hang fails, not
  stalls.
- These are characterization tests that may pass on first run: each task
  proves its test can fail by a temporary mutation, then reverts it.

---

### Task 1: Loopback latency p95

**Files:**

- Modify: `src-core/src/sync.rs` (`mod net_tests`)

**Interfaces:**

- Consumes: `receiver(a, b) -> (SocketAddr, Arc<Inbox>, Peers)`,
  `peers_with`, `send_to`, `Config::default()` (all in `net_tests`/`sync.rs`).
- Produces: test `loopback_latency_p95_under_500ms`; prints one line
  `pv14 latency n=200 p50=…ms p95=…ms max=…ms`.

- [ ] **Step 1: Write the test**

```rust
#[tokio::test]
async fn loopback_latency_p95_under_500ms() {
    // 200 sends of 1024 bytes, each send_to dials a fresh pinned TLS link.
    // sorted durations d; p95 = d[ceil(0.95 * n) - 1]
    eprintln!("pv14 latency n={n} p50={:?} p95={:?} max={:?}", d[n / 2], p95, d[n - 1]);
    assert!(p95 < Duration::from_millis(500), "p95 {p95:?}");
}
```

Each `send_to` result is `assert_eq!(r, Ok(()))`. Reuse one `Tls::pinned(a, …)`
for all sends.

- [ ] **Step 2: Prove it can fail** — set the bound to `Duration::from_micros(1)`,
      run `cargo test --lib loopback_latency -- --nocapture`, expect FAIL `p95 …`;
      restore 500 ms.

- [ ] **Step 3: Run** `cargo test --lib loopback_latency -- --nocapture` three
      times; record the three printed lines. Expected: PASS each.

- [ ] **Step 4: Run under coverage** `cargo cov` and confirm the test passes there
      too.

### Task 2: Disconnect/recover and simultaneous send

**Files:**

- Modify: `src-core/src/sync.rs` (`mod net_tests`)

**Interfaces:**

- Consumes: `peers_with`, `recording(false)`, `serve`, `send_to`, `newest`.
- Produces: tests `disconnect_then_recover_on_same_port`,
  `both_devices_send_at_once`.

- [ ] **Step 1: Write `disconnect_then_recover_on_same_port`**

Bind and `tokio::spawn(serve(...))` for `b` (as in
`aborted_serve_refuses_connections`), keep `addr`. Assertions in order:

```rust
assert_eq!(send(&"one").await, Ok(()));
h.abort(); let _ = h.await;
assert_eq!(send(&"two").await, Err("device offline"));
// Listener::bind(addr, …) again, spawn serve with the same inbox sink
assert_eq!(send(&"three").await, Ok(()));
newest(&inbox, "three").await;
```

If the rebind returns `AddrInUse`, stop: report it as a finding, do not add a
retry loop.

- [ ] **Step 2: Write `both_devices_send_at_once`**

`a` and `b` each serve (each pins the other); each sends to the other in one
`tokio::join!`, wrapped in `tokio::time::timeout(Duration::from_secs(10), …)`.
Assert both results `Ok(())`, `newest(&inbox_b, "from-a")`,
`newest(&inbox_a, "from-b")`, and each inbox `list().len() == 1`.

- [ ] **Step 3: Prove they can fail** — in each test swap one expected value
      (`Ok(())` ↔ `Err("device offline")`, `"from-a"` → `"from-x"`), run
      `cargo test --lib net_tests`, expect FAIL; revert.

- [ ] **Step 4: Run** `cargo test --lib net_tests`. Expected: all PASS.

### Task 3: No print macros in product code

**Files:**

- Modify: `src-core/src/lib.rs` (append `#[cfg(test)] mod no_print_tests`)

**Interfaces:**

- Produces: test `product_code_has_no_print_macros`.

- [ ] **Step 1: Write the test** — walk `concat!(env!("CARGO_MANIFEST_DIR"), "/src")`
      recursively with `std::fs::read_dir`; for each `.rs` file keep the text before
      the first `#[cfg(test)]`; collect `path` for any containing `print!(`,
      `println!(`, `eprint!(`, `eprintln!(` or `dbg!(`; `assert!(hits.is_empty(), "{hits:?}")`.
      Add above the cut: `// shortcut: code after a file's first #[cfg(test)] is not scanned, upgrade to a syn parse if test-only helpers move up.`
      Also assert at least 10 files were scanned, so an empty walk cannot pass.

- [ ] **Step 2: Prove it can fail** — add `eprintln!("x");` to a non-test fn in
      `status.rs`, run `cargo test --lib product_code_has_no_print`, expect FAIL
      naming `status.rs`; remove it.

- [ ] **Step 3: Run** the test. Expected: PASS.

### Task 4: Report and gates

**Files:**

- Create: `docs/verification/PV-14.md` (format as `PV-12.md`/`PV-13.md`)

- [ ] **Step 1: Write the report** — sections: header (date, machine, base
      commit), scenario table (scenario → evidence → result) covering firewall,
      disconnect, simultaneous copy, malformed payload, replay, latency, no
      plaintext on wire, no secret in logs; acceptance-criteria table; checks that
      the tests can fail; manual two-device steps (firewall rule on port 47321,
      LAN p95, `pktmon` capture per PV-10); gates; known limits. Evidence for
      existing scenarios cites: `malformed_frame_gets_reject`,
      `oversized_frame_is_refused`, protocol `rejects_*` tests,
      `replayed_bytes_fail_handshake`, `repeat_id_is_dropped`,
      `wire_carries_no_plaintext`, `two_devices_do_not_loop`,
      `closed_port_is_offline`, `debug_hides_clipboard_text`. `src-app` log check:
      `grep -rn "console\." src-app` result.

- [ ] **Step 2: Format and diff** `pnpm exec biome format --write docs/verification/PV-14.md`;
      diff must show whitespace only.

- [ ] **Step 3: Gates** `pnpm lint`, `pnpm test`, `pnpm build`, and in
      `src-core`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
      `cargo test`, `cargo cov`. Write the real results into the report.
