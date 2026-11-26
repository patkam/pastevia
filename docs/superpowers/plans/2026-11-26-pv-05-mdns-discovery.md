# PV-05 Device Discovery over mDNS Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Two Windows machines on one LAN list each other via mDNS, or the user adds an `IP[:port]` by hand; vanished devices leave the list.

**Architecture:** Portable, unit-tested logic in `src-core/src/discovery.rs` (device list, input parsing, device id). A thin `mdns-sd` adapter in `src-core/src/discovery/mdns.rs` feeds it and is excluded from coverage. Two Tauri commands expose the list to a polling React UI.

**Tech Stack:** Rust 2024, Tauri v2, `mdns-sd` 0.22, `uuid` 1 (v4), React 19 + Vitest.

**Spec:** `docs/superpowers/specs/2026-11-26-pv-05-mdns-discovery-design.md`

## Global Constraints

- Service type `_pastevia._tcp.local.`; port constant `DEFAULT_PORT = 47321`; TXT only `v=1`.
- Instance name and host name are the device id: `<id>._pastevia._tcp.local.`, `<id>.local.`.
- Device id: 32 lowercase hex chars (UUID v4 `simple()`), file `<app_data_dir>/device-id`.
- List cap `MAX_DEVICES = 64`; verify interval 30 s, verify timeout 10 s; UI poll 2 s.
- Errors carry fixed English labels only; UI maps them to Thai.
- Capability grants commands explicitly; no `core:` permissions.
- No commits until phase 7 of `/dev` (each task ends with "no commit").
- Markdown docs must pass `pnpm lint` (Biome).
- Coverage ≥ 95 % lines for `pnpm test` and `cargo cov`.

## Review Focus

1. Manual input with spaces, IPv6 with brackets, or no port → accepted and normalised; garbage → fixed error, no panic. (Task 1 tests)
2. A LAN host announcing many fake instances → list stops at 64. (Task 1 test `caps_at_64`)
3. Own announcement seen by own browser → never listed. (Task 1 test `ignores_own_id`)
4. No network / daemon start failure → app still runs, manual entries still work. (Task 3 test `add_device_works_without_discovery`)
5. Corrupt `device-id` file → replaced, not trusted. (Task 1 test `bad_id_file_is_replaced`)

---

### Task 1: Portable discovery core

**Files:**

- Create: `src-core/src/discovery.rs`
- Modify: `src-core/src/lib.rs` (add `pub mod discovery;`), `src-core/Cargo.toml` (`uuid = { version = "1", features = ["v4"] }`, `serde = { version = "1", features = ["derive"] }`)

**Interfaces:**

- Produces:
  - `pub const SERVICE_TYPE: &str = "_pastevia._tcp.local.";`
  - `pub const DEFAULT_PORT: u16 = 47321;`
  - `pub const MAX_DEVICES: usize = 64;`
  - `pub enum DiscoveryError { InvalidAddress, Unavailable(&'static str) }` with `Display` → `"invalid address"`, `"discovery unavailable: {reason}"`.
  - `pub fn is_device_id(s: &str) -> bool`
  - `pub fn parse_manual(input: &str) -> Result<SocketAddr, DiscoveryError>`
  - `pub fn load_or_create_id(path: &Path) -> std::io::Result<String>`
  - `#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)] pub struct Device { pub id: String, pub addr: String, pub manual: bool }`
  - `pub struct DeviceList` with `new(own_id: String)`, `found(&mut self, id: &str, addr: SocketAddr)`, `lost(&mut self, id: &str)`, `add_manual(&mut self, addr: SocketAddr)`, `snapshot(&self) -> Vec<Device>` (sorted by id), `mdns_ids(&self) -> Vec<String>`.

- [ ] **Step 1: Write the failing tests** (in `#[cfg(test)] mod tests`)

```rust
#[test] fn device_id_rule() {
    assert!(is_device_id(&"a".repeat(32)));
    assert!(!is_device_id(&"A".repeat(32)));
    assert!(!is_device_id(&"a".repeat(31)));
    assert!(!is_device_id("manual-1.2.3.4:1"));
}
#[test] fn parses_manual_inputs() {
    assert_eq!(parse_manual(" 192.168.1.5 ").unwrap().to_string(), "192.168.1.5:47321");
    assert_eq!(parse_manual("192.168.1.5:5000").unwrap().port(), 5000);
    assert_eq!(parse_manual("[fe80::1]:5000").unwrap().port(), 5000);
    assert_eq!(parse_manual("fe80::1").unwrap().port(), 47321);
}
#[test] fn rejects_bad_manual_inputs() {
    for s in ["", "host.local", "0.0.0.0", "224.0.0.251", "255.255.255.255", "1.2.3.4:0", "::", "1.2.3.4:99999"] {
        assert_eq!(parse_manual(s), Err(DiscoveryError::InvalidAddress), "{s}");
    }
}
#[test] fn found_lost_and_snapshot() { /* found two ids → snapshot sorted, manual=false; lost one → one left */ }
#[test] fn found_updates_address() { /* same id twice → one entry, latest addr */ }
#[test] fn ignores_own_id() { /* DeviceList::new(own) ; found(own, ..) → empty */ }
#[test] fn caps_at_64() { /* 70 distinct ids → len 64; an existing id still updates */ }
#[test] fn manual_entries() { /* add_manual twice same addr → one entry id "manual-<addr>", manual=true; not in mdns_ids() */ }
#[test] fn creates_and_reuses_id() { /* temp path: first call writes valid id, second returns same */ }
#[test] fn bad_id_file_is_replaced() { /* write "hello" → returns new valid id, file now holds it */ }
#[test] fn error_labels_are_fixed() {
    assert_eq!(DiscoveryError::InvalidAddress.to_string(), "invalid address");
    assert_eq!(DiscoveryError::Unavailable("x").to_string(), "discovery unavailable: x");
}
```

Temp paths: `std::env::temp_dir().join(format!("pv05-{}", uuid::Uuid::new_v4().simple()))`, removed at the end.

- [ ] **Step 2: Run** `cd src-core; cargo test discovery` — Expected: FAIL to compile (items missing).
- [ ] **Step 3: Implement** in `discovery.rs`. `parse_manual`: trim, try `SocketAddr::from_str`, else `IpAddr::from_str` with `DEFAULT_PORT`; reject port 0, `is_unspecified()`, `is_multicast()`, and IPv4 `is_broadcast()`. `DeviceList` holds `own_id` and `BTreeMap<String, Device>`; `found`/`add_manual` insert only if the id exists or `len < MAX_DEVICES`. `load_or_create_id`: read + trim; valid → return; else write `Uuid::new_v4().simple().to_string()` (create parent dir).
- [ ] **Step 4: Run** `cargo test discovery` — Expected: all PASS.
- [ ] **Step 5:** no commit.

### Task 2: mDNS adapter

**Files:**

- Create: `src-core/src/discovery/mdns.rs` (declared `mod mdns; pub use mdns::MdnsDiscovery;` in `discovery.rs`)
- Modify: `src-core/Cargo.toml` (`mdns-sd = "0.22"`), `src-core/.cargo/config.toml` (add `|discovery.mdns\.rs$` to the `cov` ignore regex and name it in the comment)

**Interfaces:**

- Consumes: Task 1 `DeviceList`, `SERVICE_TYPE`, `DEFAULT_PORT`, `is_device_id`, `DiscoveryError`.
- Produces: `pub struct MdnsDiscovery` with `pub fn start(own_id: &str, list: Arc<Mutex<DeviceList>>) -> Result<Self, DiscoveryError>` and `impl Drop` (unregister, stop browse, shutdown daemon, join threads).

- [ ] **Step 1: Write the ignored test** `#[test] #[ignore] fn sees_another_instance_on_this_machine()`: start two `MdnsDiscovery` with different ids and separate lists; poll up to 10 s until each list contains the other id (if two daemons on one host cannot see each other, assert only that `start` succeeds and record that in the verification doc).
- [ ] **Step 2: Run** `cargo test discovery::mdns -- --ignored` — Expected: FAIL to compile.
- [ ] **Step 3: Implement.** `ServiceDaemon::new()`; `ServiceInfo::new(SERVICE_TYPE, id, &format!("{id}.local."), "", DEFAULT_PORT, &[("v", "1")][..])?.enable_addr_auto()`; `register`; `browse(SERVICE_TYPE)`. Event thread: `ServiceResolved(r)` → instance = fullname before `"._pastevia"`; skip unless `is_device_id`; addr = first IPv4 else first IPv6 with `r.port` → `found`. `ServiceRemoved(_, fullname)` → `lost`. `_ => {}`. Ends when the receiver disconnects. Verify thread: every 30 s, for each `mdns_ids()` call `daemon.verify(format!("{id}.{SERVICE_TYPE}"), Duration::from_secs(10))`; stops via an `mpsc` stop channel with `recv_timeout(30 s)`. Map every `mdns_sd::Error` to `DiscoveryError::Unavailable("mdns")`. No logging of addresses beyond the list.
- [ ] **Step 4: Run** `cargo test discovery::mdns -- --ignored` — Expected: PASS. Then `cargo clippy --all-targets -- -D warnings` — clean.
- [ ] **Step 5:** no commit.

### Task 3: IPC commands and app wiring

**Files:**

- Modify: `src-core/src/commands.rs`, `src-core/src/lib.rs`, `src-core/build.rs`, `src-core/capabilities/default.json`; generated `src-core/permissions/autogenerated/{list_devices,add_device}.toml` (from build)

**Interfaces:**

- Consumes: Task 1, Task 2.
- Produces (in `commands.rs`, testable without Tauri):
  - `pub fn list_from(list: &Mutex<DeviceList>) -> Vec<Device>`
  - `pub fn add_to(list: &Mutex<DeviceList>, input: &str) -> Result<(), String>`
- Tauri commands in `lib.rs`: `list_devices(state: State<Discovery>) -> Vec<Device>`, `add_device(state, addr: String) -> Result<(), String>`, where `struct Discovery { list: Arc<Mutex<DeviceList>>, _mdns: Option<MdnsDiscovery> }` is managed in `setup` (id from `app.path().app_data_dir()?.join("device-id")`; `MdnsDiscovery::start(..).ok()`).

- [ ] **Step 1: Write the failing tests** in `commands.rs`:

```rust
#[test] fn add_device_works_without_discovery() {
    let list = Mutex::new(DeviceList::new("a".repeat(32)));
    assert_eq!(add_to(&list, "192.168.1.5"), Ok(()));
    assert_eq!(list_from(&list)[0].addr, "192.168.1.5:47321");
}
#[test] fn add_device_rejects_bad_input() {
    let list = Mutex::new(DeviceList::new("a".repeat(32)));
    assert_eq!(add_to(&list, "nope"), Err("invalid address".to_owned()));
    assert!(list_from(&list).is_empty());
}
```

Extend `capability_grants_only_the_clipboard_commands` (rename to `capability_grants_only_app_commands`) to also assert `"allow-list-devices"` and `"allow-add-device"`.

- [ ] **Step 2: Run** `cargo test commands` — Expected: FAIL.
- [ ] **Step 3: Implement** `list_from`/`add_to` (poisoned lock → `into_inner`), the two Tauri commands, `setup` wiring, `build.rs` command list `["read_clipboard", "write_clipboard", "list_devices", "add_device"]`, capability permissions.
- [ ] **Step 4: Run** `cargo test` and `pnpm build` — Expected: PASS; permission TOMLs generated.
- [ ] **Step 5:** no commit.

### Task 4: Device list UI

**Files:**

- Modify: `src-app/App.tsx`, `src-app/App.test.tsx`

**Interfaces:**

- Consumes: `invoke<Device[]>("list_devices")`, `invoke("add_device", { addr })`; `type Device = { id: string; addr: string; manual: boolean }`.

- [ ] **Step 1: Write the failing tests** (replace "lists the simulated devices"; route `invokeMock` by command name with `mockImplementation`; use fake timers only for the poll test):
  - `lists discovered devices`: `list_devices` → `[{id:"0123456789abcdef…", addr:"192.168.1.5:47321", manual:false}]` → region `"อุปกรณ์"` shows `"01234567"` and `"192.168.1.5:47321"`.
  - `shows a manual entry label`: manual=true row shows `"กรอกเอง"`.
  - `shows the empty device state`: `[]` → `"ยังไม่พบอุปกรณ์"`.
  - `polls every 2 seconds`: after `vi.advanceTimersByTime(2000)` `list_devices` called twice.
  - `adds a device by IP`: type `"192.168.1.9"` into label `"IP:พอร์ต"`, click `"เพิ่ม"` → `invoke("add_device", {addr:"192.168.1.9"})`, input cleared, list re-fetched.
  - `shows a Thai error for a bad IP`: `add_device` rejects `"invalid address"` → alert `"ที่อยู่ IP ไม่ถูกต้อง"`.
  - `add is disabled while the field is empty`.
- [ ] **Step 2: Run** `pnpm test` — Expected: new tests FAIL.
- [ ] **Step 3: Implement** in `App.tsx`: remove `MOCK_DEVICES`; `useEffect` fetch + `setInterval(2000)` with cleanup; list failure leaves the previous list; heading `"อุปกรณ์"`; row text `manual ? "กรอกเอง" : id.slice(0, 8)` and `addr`; form with labelled input and `Button`; add `"invalid address": "ที่อยู่ IP ไม่ถูกต้อง"` to `ERROR_TEXT`.
- [ ] **Step 4: Run** `pnpm test` and `pnpm lint` — Expected: PASS, coverage ≥ 95 %.
- [ ] **Step 5:** no commit.

### Task 5: Verification record

**Files:**

- Create: `docs/verification/PV-05.md`

- [ ] **Step 1:** Run every gate: `pnpm lint`, `pnpm test`, `pnpm build`, `cd src-core; cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo test -- --ignored discovery`, `cargo cov`. Record real counts and coverage.
- [ ] **Step 2:** Write `PV-05.md` in the PV-04 format: acceptance criteria with evidence, what was measured on this machine, what needs a second machine (two-machine discovery, firewall Private vs Public, removal time after cable pull), known limits (manual entries never expire, nothing listens on 47321 yet, Windows only).
- [ ] **Step 3:** `pnpm lint` passes on the new doc.
- [ ] **Step 4:** no commit.
