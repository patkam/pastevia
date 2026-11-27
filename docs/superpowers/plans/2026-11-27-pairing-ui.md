# Pairing UI and Wiring Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let a user pair two Windows devices from the app and revoke a paired device, using the PV-09 core.

**Architecture:** A `PairingSession` in Rust runs one pairing at a time on the tokio runtime and exposes its state as a serializable `Status`; the UI polls it every 300 ms. Thin Tauri commands in `lib.rs` call testable functions in `commands.rs` and `pairing_session.rs`. The app loads identity and `Peers` at start-up and shares them through Tauri state.

**Tech Stack:** Rust 2024, Tauri 2, tokio, React 19 + TypeScript, Vitest + Testing Library, Biome.

**Spec:** `docs/superpowers/specs/2026-11-27-pairing-ui-design.md`

**BASE:** `cb2ffa4` (main). No commits before phase 7.

## Global Constraints

- No `core:` permission in `capabilities/default.json`; `capability_grants_only_app_commands` keeps that assertion.
- `transport/pairing.rs` is not changed.
- `PAIR_PORT = 47322`; pairing binds `0.0.0.0` and dials IPv4 only.
- Polling interval while pairing: 300 ms; it stops at `paired`, `failed` or `idle`.
- No identity is regenerated on a store error; pairing is unavailable and the label is shown.
- Error labels returned to the UI are fixed English strings; the UI maps them to Thai exactly as the spec lists.
- Coverage ≥ 95 % for `pnpm test` and `cargo cov`; `lib.rs` stays excluded, so logic lives outside it.
- Gates: `pnpm lint`, `pnpm test`, `pnpm build`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo cov`.

## Review Focus

1. The user double-clicks "รออุปกรณ์" or clicks it while connecting: the second start must be refused and the first pairing must keep running (Task 1: `second_start_is_refused`).
2. The peer's name is long Thai text or contains `<script>`: it must display as plain text, unchanged (Task 4: `shows_peer_name_as_text`).
3. The status poll fails once (IPC hiccup) while a code is shown: the code must stay on screen and polling continue (Task 4: `keeps_state_when_a_poll_fails`).
4. The app is unmounted while a pairing poll runs: the timer must stop (Task 4: `stops_polling_on_unmount`).
5. Revoking a device that another action already removed: a fixed "not paired" message, no crash (Task 2: `revoke_unknown_is_not_paired`; Task 4 maps it).

---

### Task 1: Pairing session

**Files:**

- Create: `src-core/src/pairing_session.rs`
- Modify: `src-core/src/lib.rs` (`pub mod pairing_session;` only)

**Interfaces:**

- Consumes: `transport::pairing::{wait, connect, Confirm, Code, PairError}`, `transport::{Identity, Peers, PairingListener, Config}`.
- Produces:
  - `pub const PAIR_PORT: u16 = 47322;`
  - `#[derive(Clone, Debug, PartialEq, Eq, Serialize)] #[serde(tag = "state", rename_all = "camelCase")] pub enum Status { Idle, Waiting, Connecting, Code { code: String, peer: String }, Confirming, Paired { peer: String }, Failed { reason: String } }`
  - `pub struct PairingSession` with `pub fn new(port: u16) -> Self`, `pub async fn start_wait(&self, identity: Arc<Identity>, peers: Peers, name: String) -> Result<(), String>`, `pub fn start_connect(&self, ip: Ipv4Addr, identity: Arc<Identity>, peers: Peers, name: String) -> Result<(), String>`, `pub fn status(&self) -> Status`, `pub fn answer(&self, accept: bool) -> Result<(), String>`, `pub fn cancel(&self) -> Result<(), String>`.
  - Labels: `"pairing already running"`, `"pairing port in use"`, `"no code to answer"`, `"cannot cancel now"`, `"cancelled"`; other failures use `PairError`'s `Display`.

- [ ] **Step 1: Write the failing tests** in `pairing_session.rs` (`#[tokio::test(flavor = "multi_thread")]`, a free test port from binding `127.0.0.1:0` then dropping it; a helper polls `status()` every 10 ms until a predicate holds, 5 s cap):
  - `pairs_end_to_end`: session A `start_wait`, session B `start_connect(127.0.0.1)`; both reach `Code` with equal `code` and the other's name; both `answer(true)`; both reach `Paired { peer }`; each `Peers` contains the other.
  - `reject_ends_failed_and_unpinned`: B answers false → both `Failed { reason: "pairing rejected" }`, both `Peers` empty.
  - `second_start_is_refused`: during `Waiting`, `start_wait` and `start_connect` return `Err("pairing already running")`; status still `Waiting`.
  - `answer_outside_code_is_refused`: in `Idle` → `Err("no code to answer")`.
  - `cancel_while_waiting`: → `Ok`, status `Failed { reason: "cancelled" }`, port free again (a new bind succeeds).
  - `cancel_while_code_rejects`: A in `Code`, A `cancel()` → A ends `Failed { reason: "pairing rejected" }`, B ends `Failed`, nothing pinned.
  - `cancel_in_confirming_is_refused`: A answers true (→ `Confirming`), A `cancel()` → `Err("cannot cancel now")`.
  - `port_in_use_fails_visibly`: hold the port with a `TcpListener`, `start_wait` → `Err("pairing port in use")` and status `Failed { reason: "pairing port in use" }`.
  - `start_after_final_state_is_allowed`: after `Failed`, a new `start_wait` succeeds.
  - `status_serializes_for_the_ui`: `serde_json::to_value(Status::Code { code: "012345".into(), peer: "a".into() })` equals `{"state":"code","code":"012345","peer":"a"}`; `Status::Idle` is `{"state":"idle"}`.
- [ ] **Step 2: Run** `cargo test --lib pairing_session` from `src-core`. Expected: compile errors.
- [ ] **Step 3: Implement.** State: `Arc<Mutex<Inner>>` with `status`, `answer_tx: Option<oneshot::Sender<bool>>`, `task: Option<JoinHandle<()>>`. A start is allowed only in `Idle`, `Paired` or `Failed`. `UiConfirm` sets `Code { code: code.to_string(), peer }`, stores the sender, awaits the receiver (closed → `false`), and sets `Confirming` after `answer`. `cancel` aborts the task only in `Waiting`/`Connecting`; in `Code` it sends `false`. The task's result sets `Paired`/`Failed` unless the status is already `Failed { "cancelled" }`.
- [ ] **Step 4: Run** `cargo test --lib`. Expected: `test result: ok.`
- [ ] **Step 5: Record** in the ledger.

### Task 2: Command logic, start-up loading and the allowlist

**Files:**

- Modify: `src-core/src/commands.rs`
- Modify: `src-core/build.rs`, `src-core/capabilities/default.json`

**Interfaces:**

- Consumes: `keystore::{SecretStore, load_or_create}`, `transport::{Identity, Peers, Peer}`, `discovery::{parse_manual, is_device_id}`.
- Produces:
  - `pub struct Trust { pub identity: Arc<Identity>, pub peers: Peers }`
  - `pub fn load_trust(store: &dyn SecretStore, peers_path: PathBuf) -> Result<Trust, String>` (identity first, then peers; error = the failing error's `Display`).
  - `pub fn pairing_ip(input: &str) -> Result<Ipv4Addr, String>` (`parse_manual`, IPv4 only, else `"invalid address"`).
  - `#[derive(Serialize, PartialEq, Debug)] pub struct PairedDevice { pub id: String, pub name: String }`
  - `pub fn list_paired_from(peers: &Peers) -> Vec<PairedDevice>`
  - `pub fn revoke_from(peers: &Peers, id: &str) -> Result<(), String>` (`"invalid device id"`, `"device not paired"`, or the `PeersError` label).
  - `pub fn display_name(raw: Option<String>) -> String` (trim, cut to 64 `char`s, empty or `None` → `"Pastevia"`).
  - `build.rs` and the capability add `pairing_wait`, `pairing_connect`, `pairing_status`, `pairing_answer`, `pairing_cancel`, `list_paired`, `revoke_device`.

- [ ] **Step 1: Write the failing tests** in `commands.rs`:
  - `load_trust_creates_then_reuses`: `MemoryStore` + temp `peers.json` → `Ok`; second call gives the same fingerprint.
  - `load_trust_reports_corrupt_store`: `MemoryStore::holding(vec![1])` → `Err("stored identity is corrupt")`.
  - `load_trust_reports_bad_peers_file`: file `"x"` → `Err("paired-device list is invalid")`.
  - `pairing_ip_accepts_ipv4_forms`: `"192.168.1.5"` and `"192.168.1.5:47321"` → `192.168.1.5`.
  - `pairing_ip_refuses_ipv6_and_junk`: `"fe80::1"`, `"[fe80::1]:5"`, `"nope"` → `Err("invalid address")`.
  - `list_paired_hides_fingerprints`: one peer → `[PairedDevice { id: fp.device_id(), name }]`, and the JSON has only `id` and `name`.
  - `revoke_by_device_id`: removes it and `contains` is false.
  - `revoke_unknown_is_not_paired`: valid unknown id → `Err("device not paired")`.
  - `revoke_bad_id_is_refused`: `"xyz"` → `Err("invalid device id")`.
  - `display_name_rules`: `None` → `"Pastevia"`; `Some("  ")` → `"Pastevia"`; 70 × `"ก"` → 64 chars; `Some(" PC-1 ")` → `"PC-1"`.
  - extend `capability_grants_only_app_commands` with the seven new `allow-…` names; the `core:` assertion stays.
- [ ] **Step 2: Run** `cargo test --lib commands`. Expected: compile errors, then the capability test FAILS on the first missing permission.
- [ ] **Step 3: Implement** the functions; update `build.rs` command list and `default.json` permissions.
- [ ] **Step 4: Run** `cargo test --lib`. Expected: `ok`.
- [ ] **Step 5: Record** in the ledger.

### Task 3: App wiring (`lib.rs`)

**Files:**

- Modify: `src-core/src/lib.rs`

**Interfaces:**

- Consumes: Tasks 1 and 2; `keystore::credential::{CredentialStore, IDENTITY_TARGET}`; `discovery::{Discovery, id_or_ephemeral}`.
- Produces: managed state `TrustState(Result<Trust, String>)`, `PairingSession::new(PAIR_PORT)`, and seven `#[tauri::command]` wrappers registered in `generate_handler!`. Async commands for `pairing_wait`; the others sync. Each pairing command returns `Err(label)` when `TrustState` holds an error.

- [ ] **Step 1: Implement** in `setup`: `load_trust(&CredentialStore::new(IDENTITY_TARGET), data_dir.join("peers.json"))`; discovery id = `trust.identity.device_id()` when `Ok`, else the existing `id_or_ephemeral`; display name from `display_name(std::env::var("COMPUTERNAME").ok())`.
- [ ] **Step 2: Run** `cargo clippy --all-targets -- -D warnings` and `cargo test`. Expected: clean, `ok` (no new tests: `lib.rs` is excluded from coverage and holds no logic).
- [ ] **Step 3: Record** in the ledger.

### Task 4: Pairing UI

**Files:**

- Modify: `src-app/App.tsx`, `src-app/App.test.tsx`

**Interfaces:**

- Consumes: the commands and `Status` JSON from Tasks 1–3; `list_paired` → `{ id: string; name: string }[]`.
- Produces: no exports beyond `App`.

- [ ] **Step 1: Write the failing tests** in `App.test.tsx` (existing `handlers` mock; fake timers for polling):
  - `arms_and_shows_the_code`: click "รออุปกรณ์" → `pairing_wait` called; `pairing_status` returns `waiting` then `code {code:"012345", peer:"PC-2"}` → "012345" and "PC-2" visible.
  - `accepts_a_matching_code`: click "ตรงกัน" → `pairing_answer` with `{ accept: true }`; then `paired {peer:"PC-2"}` → status "จับคู่กับ PC-2 แล้ว"; `list_paired` re-read.
  - `rejects_a_code`: "ไม่ตรง" → `pairing_answer` with `{ accept: false }`.
  - `connects_from_a_device_row`: IPv4 row's "จับคู่" → `pairing_connect` with `{ addr: "192.168.1.5:47321" }`; IPv6 row (`"[fe80::1]:47321"`) has no "จับคู่" button.
  - `maps_failure_labels`: each label from the spec's table → its Thai text; `cancelled` → role status "ยกเลิกแล้ว"; unknown → "จับคู่ไม่สำเร็จ".
  - `cancel_while_waiting_and_hidden_in_confirming`: "ยกเลิก" calls `pairing_cancel`; in `confirming` no "ยกเลิก" and text "รออีกเครื่องยืนยัน".
  - `buttons_disabled_while_running`: during `waiting`, "รออุปกรณ์" and row "จับคู่" are disabled.
  - `stops_polling_at_final_state`: after `failed`, advancing 3 s adds no `pairing_status` calls.
  - `stops_polling_on_unmount`, `keeps_state_when_a_poll_fails` (one rejected poll keeps "012345" and the next poll still runs), `shows_peer_name_as_text` (`"<b>x</b>"` shown literally).
  - `lists_and_revokes_paired_devices`: `list_paired` → one entry; "ยกเลิกการจับคู่" → `revoke_device` with its `id`; empty state "ยังไม่มีอุปกรณ์ที่จับคู่"; `"device not paired"` → "อุปกรณ์นี้ไม่ได้จับคู่แล้ว".
  - `pairing_unavailable_message`: `pairing_wait` rejects with `"key store unavailable"` → "ใช้การจับคู่ไม่ได้: เข้าถึงที่เก็บกุญแจไม่ได้".
- [ ] **Step 2: Run** `pnpm test`. Expected: the new tests FAIL (elements missing).
- [ ] **Step 3: Implement** in `App.tsx` with the existing `Button`, `run` helper pattern and Thai `ERROR_TEXT`-style maps; the code in a large monospace element; polling via `setInterval` started on a pairing start and cleared at a final state and on unmount.
- [ ] **Step 4: Run** `pnpm lint` and `pnpm test`. Expected: no lint errors; all tests pass; coverage thresholds met.
- [ ] **Step 5: Record** in the ledger.

### Task 5: Verification record

**Files:**

- Create: `docs/verification/PAIRING-UI.md`

- [ ] **Step 1: Write** what was built, gates with real output, the manual two-machine check marked "not run" unless the user runs it and reports, and the spec's known limits (no sync yet, IPv4 only, port 47322 and firewall, ≤ 300 ms code delay).
- [ ] **Step 2: Run** `pnpm exec biome format --write docs/verification/PAIRING-UI.md`, diff for whitespace-only changes, then `pnpm lint`.
- [ ] **Step 3: Record** in the ledger.
