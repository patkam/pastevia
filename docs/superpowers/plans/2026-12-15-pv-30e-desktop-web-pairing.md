# PV-30e Desktop Web Pairing and Verification Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The desktop app gets "Pair a web browser" (IPC, UI, C17), treats
paired browsers as `web` peers (no auto sync, no images, kind shown), and
PV-30 closes with its docs and a recorded manual run in Chrome and Edge.

**Architecture:** `PairingSession` gains `start_web`, which runs the 30c
responder `transport::room::pair_web` on the shared `RelayLinks` under the
same generation and `begin` guard as LAN and QR pairing, so one pairing
runs at a time (C17). The room lives on the current relay session's mux,
which already ends the room when the session ends or is replaced; this plan
maps that to a shown failure. One new IPC command, `pairing_web`, feeds the
React pairing panel. Docs and the manual run finish the PV-30 acceptance.

**Tech Stack:** Rust 2024, Tauri 2, tokio, React 19 + TypeScript, Vitest,
Biome; Go relay from 30a; `mkcert` for the manual run.

**Spec:** `docs/superpowers/specs/2026-12-14-pv-30-web-client-design.md`
(Pairing through the relay: C17, Desktop (responder); Normal links,
`Peer.kind`; Web client UI, accepted-risk sentence; Tests, "Desktop" and
"Manual run"; Gates).

This is plan 5 of 5 for PV-30: 30a relay (`c96586e`), 30b and 30c
(`6042374`), 30d WASM and web client (`6236a37`, plus `cb6b20c`), 30e this.

## Already in place (do not rebuild)

- `transport::room::pair_web(links, identity, name, peers, show)`: draws
  `R` and `s`, opens the room, calls `show` with the pairing string before
  its first await, runs C22, C23 (`ROOM_DEADLINE` 120 s), C5 pending pins,
  C8, C9, C12, C13, C24, stores the browser as `Kind::Web`.
- Pending pins live only in memory (`Peers.pending`), so they are gone at
  every start (C5, desktop side).
- `RelayLinks::open_room` fails with `TransportError::Closed` when no
  session is up; a room ends with `RoomReason::Ended` when its session ends
  (`ended_session_ends_room`). `run_relay` drops the old session when
  `RelayControl` changes or restarts.
- `PairingSession::begin` refuses any start while a pairing runs
  (`"pairing already running"`).
- The desktop's `on_paired` already calls `relay_control.restart()`, so the
  next HELLO lists the new pin.
- `Peer.kind` with `Kind::App` default (`peer_without_kind_reads_as_app`).
- ADR 0002 amendment for the room path (C22).

## Global Constraints

- AGENTS.md: no comments in code or config files (tool directives such as
  `biome-ignore` and `/// <reference>` excepted); names and tests explain
  intent; mocks for system and network.
- IPC allow-list stays exact: `pairing_web` is added to `build.rs`, to
  `capabilities/default.json` as `allow-pairing-web`, and to
  `capability_grants_only_app_commands`; nothing else is added
  (spec: "the IPC command is in the allow-list and nothing else is added").
- Mobile apps get no web pairing button. The frontend decides at build
  time from `TAURI_ENV_PLATFORM`; the mobile `pairing_web` returns
  `Err("web pairing unavailable")`.
- The pairing string is shown, never copied by the app: no copy button, no
  clipboard write (the desktop's auto sync would carry it to other devices).
- Failure reasons reach the UI as fixed strings; an unknown reason shows
  the generic `pairFailed` text, as today.
- Coverage at least 95 % for `src-app` (`pnpm test`), `src-core`
  (`cargo cov`), `relay` (`go test`).
- Windows only. Chrome and Edge are run by hand; no claim for Firefox,
  Safari or mobile browsers.
- `/dev` rule: no commit until the user says yes in phase 7.

## Review Focus

- Click "Pair a web browser" while a relay is set but its session is down:
  an immediate "relay offline" failure, not a 2-minute wait
  (`web_pairing_without_session_fails_at_once`, Task 1).
- Relay setting changed or relay restarted during a web pairing: failure
  "relay session ended", no pending pin left
  (`relay_restart_fails_web_pairing`, Task 1).
- A second click or a LAN/QR start during a web pairing is refused, and a
  web start during a LAN wait is refused
  (`lan_and_qr_refused_during_web_pairing`,
  `web_pairing_refused_during_lan_wait`, Task 1).
- The pairing string stays on screen after the pairing ends: it must not
  (`failed` and `paired` carry no string; UI test
  `pairing string is gone after failure`, Task 3).
- Auto sync on with a web peer paired: the copied text goes to app peers
  only (`targets_skip_web_peers`, Task 2).

---

### Task 1: `PairingSession::start_web` and C17

**Files:**

- Modify: `src-core/src/pairing_session.rs`
- Modify: `src-core/src/transport/room.rs`, `src-core/src/sync.rs` (tests
  only, see Step 1)

**Interfaces:**

- Consumes: `transport::room::pair_web`, `RelayLinks`, `Identity`,
  `Peers`, the test helpers `transport::relay::tests::{room_pair, Node}`.
- Produces:
  - `Status::Web { string: String }`, serialised as
    `{ "state": "web", "string": "RRRR-RRRR-SSSS-SSSS-SSSS-SSSS" }`.
  - `pub fn start_web(&self, links: Arc<RelayLinks>, identity: Arc<Identity>, peers: Peers, name: String) -> Result<(), String>`
  - Web failure reasons (exact strings, used by Task 3):
    `"relay offline"` for `PairError::Transport(TransportError::Closed)`,
    `"relay session ended"` for `PairError::Room(RoomReason::Ended)`,
    `"pairing wait expired"` for `PairError::Room(RoomReason::Expired)` and
    `PairError::Timeout`, otherwise `PairError`'s `Display`.

- [ ] **Step 1: Write the failing tests** in `pairing_session.rs`. Reuse
      the browser half of `room.rs` tests (`reach`, `Browser`): make them
      `pub(crate)` inside `room::tests` and import them; do not copy.
  - `web_pairing_shows_string_then_pairs`: on `room_pair(false)`, desktop
    = node `b`. After `start_web`, `status()` becomes `Status::Web` whose
    string matches `^[0-9A-Z]{4}(-[0-9A-Z]{4}){5}$`; the browser half
    completes `initiate_room` and `confirm_room`; status becomes
    `Paired { peer: "browser" }`; `on_paired` ran exactly once;
    `b.peers.list()` holds the browser with `Kind::Web`.
  - `lan_and_qr_refused_during_web_pairing`: while `Status::Web`,
    `start_connect`, `start_link` and `start_wait` each return
    `Err("pairing already running")`, and `start_web` again returns the
    same error.
  - `web_pairing_refused_during_lan_wait`: `PairingSession::new(0)`,
    `start_wait` reaches `Waiting`; `start_web` returns
    `Err("pairing already running")`.
  - `web_pairing_without_session_fails_at_once`: `RelayLinks::default()`;
    status is `Failed { reason: "relay offline" }` within 1 s.
  - `ended_relay_session_fails_web_pairing`: in `Status::Web`,
    `b.session.abort()`; status becomes
    `Failed { reason: "relay session ended" }` within 1 s; no pending pin.
  - `relay_restart_fails_web_pairing`, in the `sync.rs` tests beside the
    private `relay_node` harness (its `RelayControl` is the `_control`
    field; rename it to `control`): in `Status::Web`, `control.restart()`;
    status becomes `Failed { reason: "relay session ended" }`.
  - `cancel_ends_web_pairing`: in `Status::Web`, `cancel()` gives
    `Failed { reason: "cancelled" }`; a browser that then joins with the
    shown string never completes `initiate_room` (error, or nothing within
    1 s) and `b.peers.list()` stays empty. Dropping `Room` clears only the
    desktop's local room, so the relay may still answer the join with
    `ROOM_PEER`; the assertion is on the outcome, not on `ROOM_PEER`.
  - `failed_and_paired_carry_no_string`: serialise `Failed` and `Paired`;
    neither JSON contains the shown string.

- [ ] **Step 2: Run** `cargo test --lib pairing_session` from `src-core`.
      Expected: FAIL, `start_web` and `Status::Web` not defined.

- [ ] **Step 3: Implement** `Status::Web { string }` and `start_web`.
      `begin(Status::Connecting)`, spawn a task running `pair_web` whose
      `show` sets `Status::Web` only if the generation still matches, then
      finish with the web reason mapping above (a `finish` variant that
      takes the reason function; LAN and QR paths keep `Display`).
      `cancel` treats `Status::Web` like `Waiting`: abort the task, bump
      the generation, `Failed { "cancelled" }`.

- [ ] **Step 4: Run** `cargo test --lib pairing_session` and
      `cargo test --lib transport::room`. Expected: PASS.

### Task 2: Web peers in the desktop, and the IPC command

**Files:**

- Modify: `src-core/src/commands.rs`, `src-core/src/autosync.rs`,
  `src-core/src/lib.rs`, `src-core/build.rs`,
  `src-core/capabilities/default.json`

**Interfaces:**

- Consumes: `Status::Web`, `start_web` (Task 1).
- Produces:
  - `PairedDevice { id, name, kind: Kind }`, serialised `"kind": "app"`
    or `"web"` (Task 3 reads it).
  - `pub fn image_target(peers: &Peers, id: &str) -> Result<(), String>`:
    `Err("images are not sent to a web browser")` for a `web` peer, the
    `find_paired` errors otherwise unchanged.
  - Tauri command `pairing_web()` (no arguments).

- [ ] **Step 1: Write the failing tests.**
  - `commands.rs`: `list_paired_reports_kind`: one app and one web peer;
    `serde_json::to_value(list_paired_from(..))` has `"kind": "app"` and
    `"kind": "web"`.
  - `commands.rs`: `image_to_web_peer_is_refused`: `image_target` gives
    the error above for the web peer and `Ok(())` for the app peer.
  - `commands.rs`: add `"pairing-web"` to the list in
    `capability_grants_only_app_commands`.
  - `autosync.rs`: `targets_skip_web_peers`: one app and one web peer,
    both reachable by relay; `targets(..)` returns only the app peer.

- [ ] **Step 2: Run** `cargo test --lib commands autosync`. Expected:
      FAIL (no `kind` on `PairedDevice`, no `image_target`, capability
      missing `allow-pairing-web`, web peer in targets).

- [ ] **Step 3: Implement.** `kind` on `PairedDevice`; `image_target`
      called first in `send_image`; `AutoSync::targets` filters
      `Kind::Web`; `pairing_web` in `lib.rs` as two functions in the
      `read_clipboard` style: `#[cfg(desktop)]` takes `TrustState`,
      `PairingSession`, `DeviceName`, `Arc<RelayLinks>` and calls
      `start_web`; `#[cfg(mobile)]` returns
      `Err("web pairing unavailable")`. Register it in
      `generate_handler!`, `build.rs` and `default.json`.

- [ ] **Step 4: Run** `cargo test` (whole crate) and
      `cargo clippy --all-targets -- -D warnings`. Expected: PASS,
      including `capability_is_exactly_the_built_commands`.

### Task 3: Pairing panel and device list

**Files:**

- Create: `src-app/platform.ts`
- Modify: `src-app/Pairing.tsx`, `src-app/App.tsx`, `src-app/i18n.ts`,
  `src-app/vite-env.d.ts`, `vite.config.ts`
- Test: `src-app/App.test.tsx`, `src-app/platform.test.ts`

**Interfaces:**

- Consumes: `pairing_web`, `{ state: "web", string }`, `kind` on
  `list_paired`, the failure strings of Task 1, the image error of Task 2.
- Produces: `export function webPairingFor(platform: string | undefined): boolean`
  (false for `"android"` and `"ios"`, true otherwise), used by
  `vite.config.ts` to define `__WEB_PAIRING__`; `PairingPanel` gains props
  `webPairing: boolean` and `relayOn: boolean`.

- [ ] **Step 1: Write the failing tests.**
  - `platform.test.ts`: `webPairingFor("android")` and `("ios")` are
    false; `("windows")`, `("macos")`, `("linux")`, `(undefined)` true.
  - `App.test.tsx`, `describe("web pairing")`:
    - `shows the pairing string and cancel`: relay set, `pairing_web`
      resolves, `pairing_status` returns
      `{ state: "web", string: "ABCD-EFGH-JKMN-PQRS-TVWX-YZ01" }`; the
      string is shown in an `output` labelled with the pairing-string
      label; Cancel calls `pairing_cancel`; no button named Copy in the
      pairing section.
    - `needs a relay`: `relay_config` returns null; the "Pair a web
      browser" button is disabled.
    - `is absent without webPairing`: `PairingPanel` with
      `webPairing={false}` has no such button.
    - `blocks LAN pairing while running`: in `web` state the Wait button
      is disabled.
    - `pairing string is gone after failure`: status goes `web` then
      `{ state: "failed", reason: "relay session ended" }`; the string is
      no longer in the document and the mapped Thai text is shown.
    - `failure reasons are mapped`: `"relay offline"`,
      `"relay session ended"`, `"pairing room failed"`,
      `"pairing device mismatch"` each show their own text (th and en);
      an unknown reason shows `pairFailed`.
    - `web peer shows its kind and gets no image button`: `list_paired`
      returns an app and a web device; the web row shows the "web
      browser" label; its Send-image button is disabled, the app's is
      not; its Send button stays enabled.

- [ ] **Step 2: Run** `pnpm exec vitest run src-app`. Expected: FAIL.

- [ ] **Step 3: Implement.** `web` in `PairingStatus` and `RUNNING`;
      `pairWeb: () => start("pairing_web", { state: "connecting" })` in
      `usePairing`; the button beside Wait, shown when `webPairing`,
      disabled when `blocked || !relayOn`; the string in a large
      `font-mono` `output` with the hint and Cancel; `kind` on
      `PairedDevice` and a muted "web browser" label in `PairedRows`;
      image button disabled for `kind === "web"`. Strings (th and en):
      `pairWeb`, `pairingString`, `pairWebHint` ("Type this on the
      Pastevia web page. It works once, within 2 minutes."), `webKind`,
      and `pairFailures` entries for `relay offline`,
      `relay session ended`, `pairing room failed`,
      `pairing device mismatch`; `errors` entry for
      `images are not sent to a web browser`. `vite.config.ts`: define
      `__WEB_PAIRING__` from `webPairingFor(process.env.TAURI_ENV_PLATFORM)`
      and add `".claude/**"` to the Vitest `exclude` (worktrees of other
      sessions were collected as tests, see `cb6b20c` session notes);
      declare `__WEB_PAIRING__: boolean` in `vite-env.d.ts`.

- [ ] **Step 4: Run** `pnpm test`, `pnpm lint`, `pnpm build`. Expected:
      PASS, `src-app` coverage at least 95 %.

### Task 4: Docs

**Files:**

- Modify: `docs/adr/0001-lan-tls-pairing.md`, `relay/README.md`,
  `README.md`
- Create: `docs/verification/PV-30.md`

- [ ] **Step 1: ADR 0001**, new section "PV-30 browser path (amendment)":
      the browser is a device with a P-256 identity running the PV-27 link
      from rustls compiled to WASM; login by `AUTH` with the
      `pastevia-relay-auth-v1` label (C4, why it cannot become a TLS 1.3
      CertificateVerify); pairing through rooms per ADR 0002's amendment;
      the accepted risks (served files, key in WASM memory and IndexedDB,
      no channel binding to the WebSocket TLS, never behind a
      TLS-terminating proxy).
- [ ] **Step 2: `relay/README.md`**: replace the "web client not in repo"
      limit with how to build it (`pnpm build:web`, serve `dist-web/` as
      `-web-root`), the one-sentence accepted risk, and that a browser
      device id must be in `allow.txt` like any device.
- [ ] **Step 3: `README.md`** prerequisites: LLVM `clang`, the
      `wasm32-unknown-unknown` target, `wasm-bindgen-cli` pinned to the
      `wasm-bindgen` crate version (0.2.130).
- [ ] **Step 4: `docs/verification/PV-30.md`** in the PV-29 layout: what
      was built (30a to 30e with commits), acceptance table (rows for the
      three Notion criteria), gate table, and limits:
  - Chrome and Edge on Windows only; Firefox, Safari, mobile not run.
  - A wrong secret leaves the browser waiting until its 2-minute deadline
    before it shows "pairing timed out"; the desktop shows the failure at
    once (30d ruling; C22 sends nothing after a bad `proof_I`).
  - The relay restart needed after adding a browser id to `allow.txt`.
  - Received text is lost when the tab closes; no store-and-forward.
  - Tool versions: clang, `wasm-bindgen-cli`, `mkcert`, Chrome, Edge.
- [ ] **Step 5: Run** `pnpm exec biome format --write` on the changed
      Markdown, diff each file (whitespace only), then `pnpm lint`.
      Expected: PASS.

### Task 5: Manual run in Chrome and Edge (with the user)

This task changes the Windows trust store and needs the user at the
machine. Ask before Step 1 and before Step 7.

- [ ] **Step 1:** `mkcert -install`, then `mkcert localhost` into a
      scratch folder outside the repo.
- [ ] **Step 2:** `pnpm build:web`; `go build` the relay; make the TCP
      relay certificate as in `relay/README.md`.
- [ ] **Step 3:** run the relay with `-web :8443 -web-cert … -web-key …
      -web-root dist-web -web-origin https://localhost:8443 -allow
      allow.txt`; the desktop app (`pnpm tauri dev`) with this relay set.
- [ ] **Step 4:** open `https://localhost:8443` in Chrome; add its device
      id and the desktop's to `allow.txt`; restart the relay; pair with
      "Pair a web browser"; record time and result.
- [ ] **Step 5:** send Thai multi-line text both ways; copy on each side;
      a second pairing with the same string is refused (C20); block
      clipboard for the site and check both fallbacks (paste box, select
      for Ctrl+C).
- [ ] **Step 6:** repeat Steps 4 and 5 in Edge.
- [ ] **Step 7:** `mkcert -uninstall`; delete the scratch folder; record
      each result, the versions and anything that failed in
      `docs/verification/PV-30.md`.

### Task 6: Gates

- [ ] **Step 1: Run** every gate in AGENTS.md, each as its own command,
      and record command and result in `docs/verification/PV-30.md`:
      `pnpm lint`, `pnpm test`, `pnpm build`, `pnpm build:web`,
      `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
      `cargo test`, `cargo cov`, the three wasm builds and clippy, the
      headless browser test (`CHROMEDRIVER` set), `gofmt -l .`,
      `go vet ./...`, `go test -coverprofile=cover.out ./...` and
      `go tool cover -func=cover.out`. Expected: all pass, coverage at
      least 95 % in all three.
- [ ] **Step 2:** commit only after the user's yes (phase 7).

## Self-check against the spec

- C17 both halves: Task 1 (`begin` guard tests, session end and restart).
- Desktop (responder) UI and IPC: Tasks 1 to 3; stored as `web` was 30c.
- `Peer.kind` shown, auto sync and images skip `web`, manual text works:
  Task 2 and 3.
- After success a new relay session lists the pin: existing `on_paired`;
  Task 1 asserts `on_paired` ran.
- Accepted-risk sentence on the desktop: not required (the spec puts it on
  the web page, done in 30d); README and ADR in Task 4.
- `docs/verification/PV-30.md`, ADR 0001 amendment, manual run: Tasks 4
  to 6.
