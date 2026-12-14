# PV-30 — Web client (design)

Date: 2026-12-14. Size: a project. Requirement: FR-10 (send across
networks). Depends on PV-27 (end-to-end TLS over any stream), PV-28 (relay
transport) and PV-29 (relay deployment and allow-list).

## Intent

A Pastevia owner sits at a computer where the app cannot be installed: a
work PC, a borrowed machine, a Chromebook. They want to send text from that
browser to their home computer, and copy text sent back, through
their own relay. Notion PV-30 asks for HTTPS, clipboard access on a user
gesture and trusted pairing, with three acceptance criteria:

1. Manual send and copy work in the supported browsers.
2. A clipboard permission denial is handled.
3. Real test results and limits are recorded.

## Goals

- A web page served over HTTPS by the relay itself. The owner pairs it
  with one or more desktop apps; afterwards it can send text to, and
  receive text from, each of them.
- The browser is a device like any other: it holds a P-256 identity and runs
  the same pinned, mutual TLS 1.3 link end to end through the relay (PV-27).
  The relay sees only TLS records.
- Pairing through the relay with a one-time pairing string the desktop
  shows and the browser user types once (C9), hardened for the browser
  (conditions below). The relay never learns the secret in it.
- The desktop marks a paired browser as a web peer and never sends it auto
  sync or images.
- Manual send ("paste from clipboard and send") and manual copy of a
  received item, each on a click, with a fallback when the browser refuses
  clipboard access.
- `docs/verification/PV-30.md` with the acceptance table, gates and limits.
- ADR 0001 gets an amendment for the browser path and relay pairing.

## Non-goals

- No auto sync, no clipboard watching, no background tab work.
- No pairing between the browser and the mobile apps (a later task). The
  mobile apps get no web pairing button.
- No LAN path from the browser. The browser reaches other devices only
  through the relay.
- No accounts or login (PV-35), no landing or download page (PV-36 to
  PV-38).
- No images: text only (FR-01 limits apply: 64 KiB).
- No history: received text lives in page memory until the tab closes.
- No store-and-forward: a device that is not connected misses what is sent,
  as in PV-28.
- No claim for Firefox, Safari or mobile browsers. Only Chrome and Edge on
  Windows are run; Firefox is not installed on this machine.
- No change to the desktop's normal LAN pairing or the PV-27 link protocol.

## Anti-goals

- The relay, or anyone on its path, reads or changes text.
- A device that was not paired can send to, or receive from, the browser.
- Any cryptography of our own: no new cipher, MAC, KDF or signature scheme.
  Everything comes from rustls and ring, as in ADR 0001.
- The browser's device key signs anything a TLS 1.3 handshake could accept
  (attack A3, see "Browser session on the relay").
- Received or sent text written to disk, `localStorage`, IndexedDB or logs.

## Accepted risk that cannot be designed away

Whoever controls the files the relay serves controls the web client: every
file, HTML, CSS, images and fonts as much as JavaScript and WASM. A changed
file (a script, or a stylesheet that changes what the page shows) can read every text and the device key. End
to end encryption protects against a relay process that only forwards bytes,
not against one whose web root was changed. The desktop and mobile apps do
not have this exposure. The web page, the README and the verification doc
state it in plain words. The relay serves the files with a strict Content
Security Policy, so a change has to be made on the relay host itself, not
through injected third-party script.

Also accepted:

- The device key is plain bytes inside WASM memory while the page runs, and
  is stored in the browser profile (IndexedDB), not in an OS credential
  store as NFR-01 asks for the apps. rustls signs synchronously and
  WebCrypto only asynchronously, so a non-extractable WebCrypto key cannot
  sign the handshake. Wrapping the key with a WebCrypto key held in the same
  IndexedDB adds no protection and is not built.
- The relay sees sizes, timing and which devices talk (PV-26).
- The browser's login to the relay is not bound to the TLS session of the
  WebSocket (browsers expose no exporter). A proxy or CDN that terminates
  TLS in front of the web listener therefore has every power of the relay,
  including changing the served files. The README says: never put the web
  listener behind a TLS-terminating proxy.

## Constraints

- AGENTS.md: no comments in code or config files; tests explain intent;
  coverage at least 95 % for `src-app` and the new web client TypeScript
  (`pnpm test`), `src-core` (`cargo cov`) and `relay` (`go test`); Biome,
  clippy with `-D warnings`, gofmt and go vet clean; IPC allow-list kept
  tight; all external input checked.
- Windows is the only platform run.
- The spike of 2026-12-14 (throwaway, not in the repo) showed: rustls
  0.23.46 with ring builds for `wasm32-unknown-unknown` (needs clang, the
  `web` feature of `rustls-pki-types`, and getrandom 0.2, 0.3 and 0.4 with
  their `js`/`wasm_js` backends); 824 KB of WASM, 278 KB gzipped; key
  generation 33 to 107 ms; a TLS 1.3 mutual pinned handshake plus WebSocket
  with the real `accept_stream` of src-core in 50 ms in Chromium; Thai
  multi-line text both ways; a wrong pin refused with `UnknownIssuer`.
- New build tools: LLVM clang and `wasm-bindgen-cli` (pinned to the
  `wasm-bindgen` crate version). The verification doc records the versions.
- The Go relay has used only the standard library. The browser needs
  WebSocket, which Go's standard library does not have, and a hand-written
  WebSocket was declined in PV-07. So the relay gains one dependency (see
  builder's calls).
- Native code in `src-core` may change shape for the shared crate (traits
  for timers or I/O, moved modules) as long as every existing test, the
  PV-27 relay tests included, passes unchanged. A test that must change is
  reported with the reason.
- Manual runs use `mkcert` on this machine: its local root CA is installed
  in the Windows store for the run and a certificate is issued for
  `localhost`. The verification doc records this and that no public domain
  was used. The root CA is removed after the run (`mkcert -uninstall`).

## Approaches

End-to-end encryption in the browser (the user picked A):

- **A. Compile rustls to WASM (picked).** The browser runs the same TLS
  1.3 configuration, verifier and envelope codec as the apps, so the other
  devices need no protocol change and the PV-27 evidence carries over. Costs
  a WASM toolchain, about 280 KB gzipped, and the key as plain bytes in
  WASM memory.
- B. A second protocol for the web (Noise or HPKE in JavaScript, or a
  WebCrypto composition). Keeps the key non-extractable, smaller bundle, but
  a second crypto stack every device must speak, our own replay and
  rotation rules, and against ADR 0001. Declined.
- Declined outright: the relay decrypts for the browser (breaks the first
  anti-goal).

Pairing the browser (the user picked P3):

- **P3. One-time pairing string with HMAC proofs (picked).** The desktop
  shows one 24-character string: an 8-character room code and a
  16-character secret `s` (80 bits). The browser user types it once. Both
  sides prove knowledge of `s` with an HMAC bound to the TLS channel, as the
  reviewed ADR 0002 QR proof, plus a proof from the desktop back. No crate
  is added. The attacker never learns `s`, so nothing it puts on a screen
  can help it. A review found it holds with C19 to C21 and the claim
  wording below.
- P1. The PV-09 six-digit code through the relay, each user typing the code
  shown on the other screen. Reviewed seven times; rounds 4 to 7 broke it
  the same way: in a man in the middle the attacker learns the code a side
  expects and puts those digits where the user looks (a peer name, a LAN
  device id, the desktop's normal view after the relay closed its modal).
  Closing every place digits can appear on a screen was judged not
  achievable (other tabs, the Wi-Fi list). Declined.
- P2. A one-time link carrying the desktop's pin and a secret (ADR 0002
  style). An 80-character link has to reach the other computer, usually
  through a channel that can leak. Declined; P3 keeps its proof and makes
  the string short enough to type.
- SPAKE2 with a six-digit secret was reviewed as an alternative and holds,
  but adds an unaudited crate (the reason option 4 of ADR 0001 was
  declined). A PAKE stays the hardening path if the 24 characters prove
  too long to type.

## Design

### Parts

1. **Shared core crate.** The code the browser must run exactly as the apps
   do moves out of `src-core` into a crate both build: the identity and
   fingerprint, the TLS configurations and verifier (`Tls`, `Trust`), the
   envelope codec (`protocol`), the PV-09 pairing exchange, and the
   generic link (`dial_stream`, `accept_stream`, `WsLink` over any
   `AsyncRead + AsyncWrite`). `src-core` re-exports it, so its callers and
   tests do not change. No security logic is copied into the browser.
2. **WASM crate.** A thin layer over the shared crate, built with
   `wasm-bindgen`: identity generation and load, a relay session over the
   browser's WebSocket, pairing, send and receive. JavaScript only moves
   bytes and drives the UI.
3. **Relay web endpoint (Go).** A second, optional listener that serves the
   web client files and a WebSocket endpoint for browsers.
4. **Relay rooms (Go and Rust).** A one-shot room that lets one armed
   device and one joining device reach each other for pairing.
5. **Desktop "pair a web browser" (Rust and UI).** Arms a room on its
   normal relay session and runs the room responder (C22) through it.
6. **Web client UI (React/TS).** Pair, send, receive, copy, forget.

### Relay web endpoint

New flags, all off unless `-web` is set:

| Flag          | Meaning                                                  |
| ------------- | -------------------------------------------------------- |
| `-web`        | listen address of the HTTPS listener, for example `:443` |
| `-web-cert`   | certificate chain PEM trusted by browsers                |
| `-web-key`    | its private key PEM                                      |
| `-web-root`   | directory of the built web client files                  |
| `-web-origin` | the page origin, for example `https://relay.example`     |

- `-web` set without the other four stops the relay at start (exit 2).
- `-web-root` must hold only the built files: everything in it shares the
  origin, and so the device key's storage.
- The listener never asks for a client certificate (browsers would prompt).
- `GET` of a file under `-web-root` serves it with
  `Content-Security-Policy: default-src 'none'; script-src 'self'
  'wasm-unsafe-eval'; style-src 'self'; font-src 'none'; img-src 'self';
  connect-src 'self'; base-uri 'none'; form-action 'none';
  frame-ancestors 'none'`, plus `X-Content-Type-Options: nosniff` and
  `Referrer-Policy: no-referrer`. No directory listing.
- `GET /v1/ws` upgrades to WebSocket. The `Origin` header must equal
  `-web-origin`; any other origin is refused. The relay never derives the
  origin from `Host` or `Origin`.
- The same limits as the TCP port apply: total connections, per-IP
  connections, rate and burst, idle close.

### Browser session on the relay

One WebSocket binary message carries one relay frame, without the 4-byte
length prefix of the TCP port. After the upgrade:

1. Relay to browser: `CHALLENGE { nonce: 32 random bytes }`.
2. Browser to relay: `AUTH { cert: DER, sig }`, where `sig` is ECDSA
   P-256 SHA-256 by the device key over
   `"pastevia-relay-auth-v1" || 0x00 || nonce || origin`, `origin` being the
   UTF-8 origin of the page. The relay builds the message with its
   configured `-web-origin`, never with a value from the request. It checks that `cert` is one ECDSA
   P-256 certificate, verifies `sig` with its public key, and takes
   `id = SHA-256(cert)` as on the TCP port.
3. The allow-list check runs on `id` exactly as on the TCP port.
4. From here the session is a normal relay session: HELLO, SEND, DELIVER,
   PING, PONG, NACK, routed by the same code as TCP sessions.

Why the label (condition C4): a TLS 1.3 CertificateVerify signs a message
that starts with 64 bytes of `0x20`. The signed message here starts with
`p`, so a relay cannot turn this login into a handshake signature (attack
A3). A test feeds a challenge whose signed message would start with 64
spaces and checks that no such signature can be produced.

### Rooms

New frames on both ports:

| Frame        | Direction       | Body                                  |
| ------------ | --------------- | ------------------------------------- |
| `ROOM_OPEN`  | device to relay | room code (8 characters)              |
| `ROOM_JOIN`  | device to relay | room code                             |
| `ROOM_PEER`  | relay to device | the other device's full id (32 bytes) |
| `ROOM_ERROR` | relay to device | reason byte: unknown, taken, expired  |

- Rooms run on a device's normal relay session. The relay keeps one session
  per id (`register` replaces the old one), so a second session for pairing
  would knock out the first; there is none.
- HELLO with no peers becomes valid (today Go `parseHello` and Rust
  `read_frame` refuse it), so a desktop with no paired device can hold a
  session to open a room and a new browser can hold one to join. With no
  peers, such a session can only use rooms.
- The room code is 8 characters of Crockford base32 from the system random
  generator of the arming device, new for every arming (C7). It only
  addresses the room; the security comes from the secret `s` (C9).
- One open room per device id. A `ROOM_OPEN` whose code is already open
  gets `ROOM_ERROR taken`; the first room stays. The total cap on open rooms
  is at least the allow-list size, so allow-listed devices cannot fill it
  for each other. The relay closes a session after 3 joins that fail as
  unknown or taken.
- Inside a room, the two sessions may carry one pairing link and at most
  64 KiB in total; beyond that the room closes. A room is a pairing door,
  not a pipe.
- A room lives at most 2 minutes or until its opening session closes.
- The first `ROOM_JOIN` with that code takes the room; every later join gets
  `ROOM_ERROR taken`. Each side gets `ROOM_PEER` with the other's id. The
  relay then lets exactly these two session objects (not these two ids)
  send to each other until either closes or the room's 2 minutes end. A
  session that replaces one of them does not inherit the exception.
- Both devices must pass the allow-list.

### Pairing through the relay

Both sides, for this path only. The PV-09 commit, nonce, reveal and code
steps are not run here; the exchange keeps PV-09's framing (one message per
step, C1) and its single TLS connection per arming (C3). Expiry is C19 and
C23, not the PV-09 arm and exchange timers.

- **C22, a separate room responder.** The desktop runs the room path with
  its own function, not `respond()` or `finish()`. Its first and only
  acceptable message is `proof_I`; anything else (`hello`, `nonce`,
  `reveal`, an unknown or malformed message) ends the arming as a failed
  pairing and discards `s`. It never shows a code, never calls a `Confirm`
  with a code, and sends no byte, neither a name nor `proof_R`, before
  `proof_I` has been checked. Without this, a relay that sends `hello`
  instead of `proof_I` would reach the PV-09 code path (ADR 0002 allows it
  there) and bring back the broken P1. ADR 0002 gets an amendment saying
  the room path does not take `hello`.
- **C23, desktop deadline.** The desktop has a hard local deadline of 2
  minutes from the click on "Pair a web browser", covering the wait for
  `ROOM_PEER`, the accept and the whole exchange. It does not rely on the
  relay's room expiry. At the deadline, or at any end, it discards `s` and
  shows a failure.
- **C24, exact proof inputs.** `B` is
  `export_keying_material(32, "EXPORTER-pastevia-pair-v1", no context)` of
  the pairing-mode TLS connection carried in the room link (not the TLS of
  the WebSocket or the relay session). `fp_I` and `fp_R` are the raw
  32-byte SHA-256 of each certificate's DER (not hex, not the 16-byte
  device id). `R` is the 8 canonical upper-case ASCII bytes. Every part has
  a fixed length, so the concatenation is unambiguous; test vectors pin
  these encodings.

- **C9, the pairing string and the proofs.**
  - On "Pair a web browser" the desktop draws, from the system random
    generator, a room code `R` (8 Crockford base32 characters, 40 bits) and,
    separately, a secret `s` (16 characters, 80 bits), new for every arming
    and kept only in memory. It shows `RRRR-RRRR-SSSS-SSSS-SSSS-SSSS` and
    sends `ROOM_OPEN R`.
  - The browser user types the whole string into one field. The browser
    decodes it canonically: case ignored, `I` and `L` read as `1`, `O` as
    `0`, hyphens and spaces dropped; anything that is not exactly 24
    Crockford characters after that is refused on the page and nothing is
    sent. `R` goes into `ROOM_JOIN`; `s` never leaves the browser.
  - The HMAC key is the 10 bytes `s` decodes to, on both sides, never its
    text.
  - After the pairing-mode TLS handshake (C8), with `B` the TLS exporter of
    ADR 0002 and `fp_I`, `fp_R` the browser's and the desktop's
    certificate fingerprints:
    `proof_I = HMAC-SHA256(s, "pastevia-pair-relay-v1-I" || B || fp_I || fp_R || R)`
    and
    `proof_R = HMAC-SHA256(s, "pastevia-pair-relay-v1-R" || B || fp_I || fp_R || R)`.
  - The browser sends `proof_I` first. The desktop checks it in constant
    time, then discards `s` whatever the result; a mismatch ends the arming
    as a failed pairing, with no second try. Only after a match does the
    desktop send `proof_R`, which the browser checks in constant time; a
    mismatch is a failed pairing.
  - `proof_I` carries no name (unlike the ADR 0002 `proof` message). Names
    (`hello`) are exchanged only after both proofs, then each side stores
    the other as pending (C5) and both send `confirm`. There is no
    accept prompt: arming and typing the string are the users' consent.
  - This extends the ADR 0002 proof (`qr` in `pairing.rs`) with the
    responder proof and the bindings above; LAN and QR pairing are
    unchanged.
- **C8, the room peer is the TLS peer.** Each side aborts unless the
  fingerprint of the pairing-mode TLS certificate equals the id in its
  `ROOM_PEER`.
- **C15, fixed roles.** The desktop is always the responder and the browser
  always the initiator; each uses only its own label. The role never comes
  from `ROOM_OPEN`/`ROOM_JOIN`, the TLS direction or any relay message.
- **C19, browser deadline.** The whole exchange on the browser, from the
  click to both confirms, has a hard deadline of 2 minutes. At the deadline,
  or at any end, the browser wipes `s` and shows a failure. Without it a
  relay could hold the browser waiting for `proof_R` while it grinds `s`
  from a captured `proof_I`.
- **C20, used room codes are remembered.** The browser stores the SHA-256 of
  every room code in IndexedDB before it sends `ROOM_JOIN` with it, and
  refuses one again, across reloads, so a pairing string typed a second
  time is never used. "Forget this browser" keeps this list. A tab without
  the Web Lock (C10) does not open the database.
- **C21, the input field.** The field has `autocomplete="off"`,
  `spellcheck="false"`, `autocapitalize="off"` and `autocorrect="off"`, is
  not a password field and is not inside a `<form>` (no submit), so neither autofill, cloud spellcheck nor a password manager keeps
  or sends the string.
- **C12, failure is shown.** A `ROOM_ERROR`, a missing `ROOM_PEER` before
  the room expires, a second link or handshake from the room peer, or a
  link from any other id ends the arming as a failed pairing on that screen.
  Both sides take only the first link from the room peer, and a failed or
  second handshake also ends the arming (unlike `accept_one()`, which
  retries); neither side hands
  room-peer frames to their pinned accept path, even if that peer is
  already paired. Errors and relay reason bytes map to fixed strings; an
  unknown reason byte maps to one generic string.
- **C13, existing pins.** A pending pin never overwrites or downgrades a
  trusted pin for the same id (as `repair_rejected_keeps_old_pin`). Turning
  pending into trusted is an atomic file write; a failed removal is a
  storage error, as in ADR 0001.
- **C5, pending pin, on both sides.** The pin is stored as pending only
  after `proof_R` has been checked (both proofs), and becomes trusted only after both `confirm` messages.
  Pending pins are invisible to every trust check: the TLS verifier, HELLO
  peer lists, the relay `route` check and the send targets. The browser
  deletes pending pins at every page load, after it holds the Web Lock
  (C10), so a second tab cannot delete a pairing in progress. The desktop
  deletes a pending pin when the exchange ends without both confirms, and
  at start. Today `finish()` adds a trusted pin before `confirm`; this path
  needs the pending store.
- **C17, one pairing at a time.** While a room pairing runs, LAN and QR
  arming are disabled. On the desktop, the pairing is bound to the
  `run_relay` session it opened the room on: if that session is replaced
  or ends, the pairing is cancelled and shown as failed.
- After success both sides start a new relay session whose HELLO lists the
  new pin. The room's send exception is never used for normal links.

Desktop (responder):

- The pairing screen gets "Pair a web browser". The desktop makes sure its
  `run_relay` session is up (it now connects with a relay set even with no
  peers), sends `ROOM_OPEN` and shows the pairing string.
- On `ROOM_PEER` it accepts exactly one pairing-mode TLS link from that id
  over relay frames and runs the room responder (C22) with C1, C3, C5, C8,
  C9, C12, C13, C17, C23 and C24. Expiry is a failed pairing.
- The new peer is stored with kind `web`.

Browser (initiator):

- **C3-B, one dial per click.** One click on "Pair" makes one join and one
  dial. The pairing is bound to the relay session it started on (its
  epoch): if that session ends, the pairing is cancelled and frames that
  arrive on a later session are ignored. No automatic retry. Every failure
  stays on screen until the user dismisses it.
- **C10, one tab.** The page takes a Web Lock for the identity; a second tab
  shows "Pastevia is open in another tab" and does nothing, so two tabs
  never replace each other's relay session or race on pending pins.
- **C11, nothing from a link.** The pairing string is only ever typed. The
  page reads nothing from its URL or fragment.

Claim, assuming the relay does not change the files it serves (the
accepted risk above): with C1, C3, C3-B, C4, C5, C8 to C13, C15, C17 and
C19 to C24, a relay that plays man in the middle or impersonates one side
gets one online guess at `s` per arming, which succeeds with probability
2^-80; guessing `s` offline from a captured `proof_I` takes about 2^79
HMAC-SHA256 evaluations on average, within each side's local 2-minute
deadline (C19, C23); a pairing
string is worthless once its arming ends; and every failed attempt is shown
on at least one screen. A relay can drop the last `confirm` so one side
succeeds and the other fails: the successful side keeps a pin only if both
confirms arrived, and that pin belongs to the real peer, which proved `s`.
Review: a first round on P3 found it holds with C19 to C21; a second round
on the written text found it holds with C22 to C24 (above all C22, without
which a `hello` downgrade reaches the broken P1). C22 to C24 are not yet
reviewed on their own.

### Normal links

- The browser keeps one relay session open while the tab is open, with
  HELLO listing its trusted pins.
- To send, the browser dials each chosen device through the relay with
  `Tls::pinned` (browser as TLS client), as the apps do (PV-28).
- To receive, the browser accepts links from its pinned devices (browser as
  TLS server). Received text is acknowledged with the existing `ack`
  envelope and shown in a list; a repeated message id is dropped.
- The desktop sees the browser as a paired device of kind `web`, with the
  name the browser user chose. `Peer` gains `kind` (`app` or `web`; a stored
  list without the field reads as `app`). Auto sync and image sends skip
  `web` peers; a manual text send to a `web` peer works as to any device.
  The device list shows the kind. Revoking it removes its pin as for any
  device.

### Web client UI

Thai and English, the same strings style as `src-app`. A sketch:

```text
┌ Pastevia web ─────────────────────────────┐
│ Send to: [Home PC ▾]                      │
│ [ Paste from clipboard and send ]         │
│ ┌ or type / paste here ─────────────────┐ │
│ │                                       │ │
│ └───────────────────────────────────────┘ │
│ [ Send ]                                  │
│ Received                                  │
│  Home PC · 10:42  "ข้อความ..." [ Copy ]   │
│ Devices · Forget this browser             │
└───────────────────────────────────────────┘
```

- "Paste from clipboard and send" calls `navigator.clipboard.readText()`
  inside the click handler. On `NotAllowedError`, a missing API or any
  other failure, the page focuses the text box and says "The browser did
  not allow clipboard access. Paste here with Ctrl+V, then press Send".
- "Copy" calls `navigator.clipboard.writeText()` inside the click handler.
  On failure, the item's text is selected in a read-only box with "Press
  Ctrl+C to copy".
- First visit: the page shows its device id (64 hex) with "Add this id to
  the relay's allow.txt and restart the relay", then the pairing step.
- "Forget this browser" deletes the identity and pins from IndexedDB, and
  keeps the list of used room codes (C20).
- The page states the accepted risk above in one sentence on the devices
  screen.

### Errors and limits

- Text over 64 KiB is refused before sending, with a message.
- A device that is not connected shows "device offline", as in PV-28.
- A WebSocket that drops is reconnected with backoff for normal links
  only; a pairing in progress is cancelled and never resumed (C3-B).

## Tests (the acceptance evidence)

- Shared crate: the existing `src-core` TLS, protocol, pairing and PV-27
  relay tests keep passing after the move.
- WASM crate: unit tests run natively where the code is not glue; a
  `wasm-bindgen-test` run in headless Chrome covers a pinned round trip
  against a native peer and a wrong pin refused.
- Relay (Go): WebSocket upgrade and origin check; challenge and AUTH
  (valid, wrong key, wrong label, non-P-256 certificate); allow-list on web
  sessions; origin taken from `-web-origin` only; routing between a web
  session and a TCP session; HELLO with no peers can use rooms and nothing
  else; rooms (open, join, taken, duplicate open keeps the first, one room
  per session, total cap, close after 3 failed joins, expired, closed
  opener, both allow-listed, the send exception ends with the session
  object and is not inherited by a replacing session); CSP and other
  headers; flag validation.
- Desktop: relay pairing responder with an in-memory relay; C1, C3, C8,
  C9 and C5 over the relay; C22 (`hello`, `nonce`, `reveal` or garbage as
  the first message ends the arming, discards `s` and shows no code; no
  byte is sent before `proof_I` is checked); C23 (failure at 2 minutes
  while the relay keeps the room open); `s` discarded after the first proof check
  whatever the result; a pending pin is refused by the verifier, HELLO and
  `route`; pending pins removed at start; LAN and QR arming refused during
  a room pairing and a replaced session cancels it (C17); `Peer.kind` read
  with and without the field; auto sync and images skip `web` peers; the
  IPC command is in the allow-list and nothing else is added.
- Proofs: fixed test vectors give the same `proof_I` and `proof_R` natively
  and in WASM; the two labels give different proofs; a reflected
  `proof_I` is refused as `proof_R`; a wrong `s` ends the exchange with no
  second try; a proof over another `B`, fingerprint or room code is
  refused; test vectors pin the encodings of `B`, `fp_I`, `fp_R` and `R`
  (C24).
- Pairing string: canonical decode (case, `I`/`L`/`O`, hyphens and spaces),
  wrong length or a non-Crockford character refused with nothing sent, `R`
  and `s` drawn separately, the key is the decoded bytes.
- Browser pairing: C3-B (a dropped session cancels the pairing, no second
  dial, frames from a later session ignored), C5 (pending pin deleted at
  load after the lock, and invisible to trust checks), C8 (certificate
  differs from `ROOM_PEER` aborts), C10 (second tab inert), C11 (URL
  ignored), C12 (room error, missing peer, a second link and a foreign id
  each show a failure; room-peer frames never reach the pinned accept path,
  on both sides), C13 (pending never overwrites a trusted pin; failed
  removal is a storage error), C15 (no role from relay messages), C19 (a
  relay that withholds `proof_R` gets a failure at 2 minutes and `s` is
  wiped), C20 (a room code used before a reload is refused after it, the
  hash is stored before `ROOM_JOIN`, forget keeps the list), C21 (field
  attributes, no form), and the room byte cap.
- Web UI (Vitest): send through `readText`, denial falls back to the text
  box, copy through `writeText`, copy failure falls back to selection,
  oversize text refused, forget clears storage.
- Manual run, recorded in `docs/verification/PV-30.md`: Chrome and Edge on
  Windows, against a relay built from this branch on this machine, paired
  with the desktop app, send and copy both ways, a denial in each browser.

## Gates

`pnpm lint`, `pnpm test`, `pnpm build`, `cargo fmt --check`,
`cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo cov`
(at least 95 % lines), `gofmt -l .`, `go vet ./...`,
`go test -coverprofile`, total at least 95 %. The WASM build and its
headless test are added to the gate list.

## Builder's calls

- The relay's WebSocket library: `github.com/coder/websocket` (ISC), the
  first dependency of `relay/`. Reported as a scope change.
- Folder names: the shared crate, the WASM crate and the web client
  TypeScript (suggested `src-core/proto/`, `src-wasm/`, `src-web-client/`).
  `src-web/` stays for the PV-36 site.
- How the shared crate handles timers without tokio's runtime in the
  browser.
- Whether the web client reuses `src-app` components and i18n or copies the
  few it needs.
- The message names and framing of `proof` on the room path, within PV-09's
  one-message-per-step rule.
- Split of the work into Notion sub-tasks in the plan.
