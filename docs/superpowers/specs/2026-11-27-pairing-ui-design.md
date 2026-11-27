# Pairing UI and wiring (design)

## Intent

PV-09 built device trust and the pairing protocol in the Rust core only, so
people still cannot pair. This task wires that core into the Tauri app: two
Windows devices can be paired from the UI, the user sees and confirms the
6-digit code on both, and a paired device can be revoked from a list.

Follows `docs/adr/0001-lan-tls-pairing.md` (PV-09 amendment) and the
"Known limits" of `docs/verification/PV-09.md`, which name this task.

## Goals

- At start-up the app loads the device identity from the Windows Credential
  Manager and the paired-device list from `peers.json` in app data.
- Discovery announces the fingerprint-derived device id.
- Tauri commands, each with its own permission in the capability, to arm,
  connect, read the pairing status, answer the code, cancel, list paired
  devices and revoke one.
- A React section for pairing (wait / connect, code with accept and reject,
  failure and expiry messages) and a paired-device list with revoke.

## Non-goals

- Sync over the paired link (no sync listener runs yet; a later task).
- Changing the pairing protocol, its deadlines or its messages.
- mDNS TXT records or a second announced port.
- Renaming a paired device, or choosing the local display name in the UI.
- macOS, iOS, Linux.

## Anti-goals

- No `core:` permission in the capability; the existing test that forbids
  it stays.
- No silently regenerated identity: a store error is shown, and pairing is
  off, until the cause is fixed.
- No code, nonce or key in logs or error strings; the UI shows the code only
  while the user decides.

## Approaches

How the UI learns the pairing state (user's choice):

- A (chosen): polling. `pairing_status` returns the current state; the UI
  polls it every 300 ms while a pairing runs, as it already polls
  `list_devices`. No new permission class; the code appears up to 300 ms
  late.
- B: Tauri events (`pairing-code`, `pairing-result`). Instant, but needs
  `core:event:allow-listen`, which the capability rule forbids.

How the initiator finds the responder's pairing port (my call, stated to
the user): a fixed port, `PAIR_PORT = 47322`, next to the sync port 47321.
The initiator takes the IP of a device from the device list and dials that
port. An mDNS TXT entry was the alternative; it adds announcement changes
for no gain while the port is fixed. If 47322 is taken, arming fails with a
visible error.

## Design

### Start-up (`lib.rs`, kept thin; logic in a testable module)

- `keystore::load_or_create(&CredentialStore::new(IDENTITY_TARGET))` and
  `Peers::load(app_data_dir/peers.json)`. Either failing leaves pairing
  unavailable: the pairing commands return the store's fixed label
  (`"key store unavailable"`, `"stored identity is corrupt"`,
  `"paired-device list unavailable"`, `"paired-device list is invalid"`), and
  the UI shows it in Thai. Nothing is regenerated.
- Discovery's own id is `identity.device_id()`. If the identity did not
  load, discovery keeps the existing fallback (`id_or_ephemeral`), so device
  discovery still works.
- The local display name is `COMPUTERNAME`, cut to 64 characters; empty or
  missing becomes `"Pastevia"`.

### Pairing session (new module `src-core/src/pairing_session.rs`)

One pairing at a time per app. A `PairingSession` holds a
`Mutex<Status>`, the answer channel for the current code, and the task
handle.

`Status`, serialized for the UI (`#[serde(tag = "state")]`, camelCase):

- `idle`
- `waiting` (armed, no connection yet)
- `connecting`
- `code { code: "012345", peer: "<name>" }` (waiting for this user)
- `confirming` (this user answered, waiting for the peer)
- `paired { peer }`
- `failed { reason }` where `reason` is the fixed `PairError` label, or
  `"cancelled"`, or `"pairing already running"`.

Operations (plain methods, unit-tested without Tauri):

- `start_wait(identity, peers, name)`: bind `PairingListener` on
  `0.0.0.0:PAIR_PORT` (bind failure → `failed { "pairing port in use" }`,
  its own label so the UI can tell it apart from an interrupted pairing),
  set `waiting`, spawn `pairing::wait`.
- `start_connect(ip, identity, peers, name)`: `connecting`, spawn
  `pairing::connect` to `ip:PAIR_PORT`.
- Starting while a pairing runs is refused with
  `"pairing already running"` and leaves the running one untouched.
- `status() -> Status`.
- `answer(accept: bool)`: valid only in `code`; sends the answer and moves
  to `confirming`. Any other state: error `"no code to answer"`.
- `cancel()` (builder-check decision; no change to `transport/pairing.rs`):
  - in `waiting` or `connecting`: aborts the task, which drops the listener
    or link, and sets `failed { "cancelled" }`. No pin can exist yet: the
    core saves a pin only after the local user accepts a code.
  - in `code`: answers reject through the normal path, so the core's own
    undo runs and the peer hears the rejection; the end state is
    `failed { "pairing rejected" }`.
  - in `confirming`: refused (`"cannot cancel now"`); the UI shows no
    cancel button there. The core's 60 s limit still ends it. Aborting here
    could undo our pin after the peer already saw our acceptance.
- The task's end sets `paired { peer }` or `failed { reason }`.

`UiConfirm` implements `Confirm`: it stores `code { … }` in the status and
awaits the answer channel. If the session is cancelled, the channel closes
and the answer counts as reject.

### Commands (`commands.rs` holds the logic; `lib.rs` the thin wrappers)

| Command           | Args           | Returns             |
| ----------------- | -------------- | ------------------- |
| `pairing_wait`    | —              | `()` or error label |
| `pairing_connect` | `addr: String` | `()` or error label |
| `pairing_status`  | —              | `Status`            |
| `pairing_answer`  | `accept: bool` | `()` or error label |
| `pairing_cancel`  | —              | `()`                |
| `list_paired`     | —              | `[{ id, name }]`    |
| `revoke_device`   | `id: String`   | `()` or error label |

- `pairing_connect` accepts `IP` or `IP:port` from the device list; it is
  parsed with `discovery::parse_manual` and the port is replaced by
  `PAIR_PORT`. Bad input: `"invalid address"`. IPv4 only (builder-check
  decision): the responder binds `0.0.0.0`, so an IPv6 address is
  `"invalid address"` too, and the UI shows no "จับคู่" button on IPv6
  rows.
- `list_paired` returns `id = fingerprint.device_id()` and the stored name;
  the full fingerprint never leaves Rust.
- `revoke_device(id)`: `id` must pass `is_device_id`, else
  `"invalid device id"`; no match is `"device not paired"`; a write failure
  is the `PeersError` label.
- `build.rs` lists the seven commands; `capabilities/default.json` grants
  `allow-<command>` for each; the capability test checks all eleven and
  still forbids `core:`.

### UI (`src-app/App.tsx`, existing style and Button)

- Section "จับคู่อุปกรณ์":
  - Button "รออุปกรณ์" (arm) and, on each discovered device row, a
    "จับคู่" button (connect to its IP). Both disabled while a pairing
    runs or when pairing is unavailable.
  - While `waiting` / `connecting`: text plus "ยกเลิก".
  - On `code`: the six digits in large monospace, the peer name, the
    instruction "ตรวจว่ารหัสตรงกับอีกเครื่อง", buttons "ตรงกัน" and
    "ไม่ตรง".
  - `confirming`: "รออีกเครื่องยืนยัน".
  - `paired`: "จับคู่กับ <name> แล้ว" (role status).
  - `failed`: Thai message per label (role alert). Mapping
    (builder-check decision):
    - `pairing wait expired` → "หมดเวลารออุปกรณ์ จับคู่ไม่สำเร็จ"
    - `pairing protocol error`, `pairing connection failed` →
      "การจับคู่ถูกขัดจังหวะ อาจมีการรบกวนในเครือข่าย"
    - `pairing timed out` → "หมดเวลายืนยัน จับคู่ไม่สำเร็จ"
    - `pairing rejected` → "การจับคู่ถูกปฏิเสธ"
    - `pairing port in use` → "พอร์ต 47322 ถูกใช้อยู่ เปิดรอไม่ได้"
    - `could not save the paired device` and the store labels →
      "บันทึกอุปกรณ์ที่จับคู่ไม่ได้"
    - `cancelled` → "ยกเลิกแล้ว" (status, not alert)
    - anything else → "จับคู่ไม่สำเร็จ"
- Polling: `pairing_status` every 300 ms from the moment a pairing starts
  until it reaches `paired`, `failed` or `idle`; then stop.
- Section "อุปกรณ์ที่จับคู่แล้ว": names with a "ยกเลิกการจับคู่" button
  each; empty state "ยังไม่มีอุปกรณ์ที่จับคู่". Refreshed after a pairing
  ends and after a revoke.
- The peer name is shown as text (React escapes it); it is untrusted input
  limited to 64 characters by the core.

## Tests

- Rust (`pairing_session.rs`, `commands.rs`): status moves through
  `waiting → code → confirming → paired` with two sessions on loopback using
  a test port (the port is a parameter internally; the public constant is
  47322); reject path; second start refused; answer outside `code`
  refused; cancel while waiting and while showing a code (nothing pinned,
  peer sees a rejection); cancel refused in `confirming`; bind failure on a
  taken port gives `pairing port in use`; `pairing_connect` address parsing
  (IPv6 refused);
  `list_paired` hides fingerprints; `revoke_device` validation, not-found
  and success; display-name fallback; capability test updated.
- Frontend (`App.test.tsx`, `invoke` mocked as today): arm then code then
  accept calls `pairing_answer` with `true`; reject; each failure label
  mapped to Thai; expiry text; cancel; buttons disabled while running;
  polling stops at a final state (fake timers); paired list and revoke;
  pairing unavailable message.
- Manual: two Windows machines on one LAN pair, both show the same code,
  revoke removes the entry. Recorded as done or not done in the
  verification file; never claimed without running.

## Left to the builder

- Exact component split inside `App.tsx` (one file or small components).
- Thai wording beyond the strings above.
- How the session spawns tasks (`tauri::async_runtime::spawn` in the app,
  a tokio runtime in tests).

## Known limits to record

- Pairing works, but nothing syncs over the pin yet.
- IPv4 only for pairing.
- Port 47322 must be free and allowed through the Windows firewall; the
  firewall prompt is Windows' own.
- The code may appear up to 300 ms after the core has it (polling).
