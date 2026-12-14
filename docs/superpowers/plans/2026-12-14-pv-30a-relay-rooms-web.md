# PV-30a Relay Rooms and Web Endpoint Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give the Go relay one-shot pairing rooms on both ports and an
optional HTTPS listener that serves the web client files and carries browser
relay sessions over WebSocket, authenticated by a signed challenge.

**Architecture:** All code stays in `relay/` (package `main`). A session
moves from a raw `net.Conn` to a small `link` interface with a TCP and a
WebSocket implementation, so routing, limits and rooms are one code path for
both ports. Rooms live on `Server` behind the existing mutex and bind a
send exception to two session objects. The web listener shares the TCP
port's connection counters through a limiting listener.

**Tech Stack:** Go 1.27.4, `github.com/coder/websocket` v1.8.16 (the first
module dependency of `relay/`), Biome for Markdown.

**Spec:** `docs/superpowers/specs/2026-12-14-pv-30-web-client-design.md`
(sections "Relay web endpoint", "Browser session on the relay", "Rooms").
This is plan 1 of 5 for PV-30: 30a relay, 30b shared crate, 30c room
pairing in Rust, 30d WASM and web client, 30e desktop UI and verification.

## Global Constraints

- No comments in code, Dockerfile or config (AGENTS.md); names and tests
  carry intent.
- One new module dependency only: `github.com/coder/websocket` v1.8.16.
  Reported as a scope change in the final summary.
- `relay/` coverage from `go test -coverprofile=cover.out ./...` stays at
  least 95 %; `gofmt -l .` prints nothing; `go vet ./...` exits 0.
- Every existing test passes unchanged, except `TestParseHello`, whose
  empty-HELLO case moves from refused to accepted (spec: HELLO with no
  peers becomes valid). Report it.
- Device id: SHA-256 over the certificate DER, 32 bytes, on both ports.
- Log lines stay inside `log_test.go`'s allow-lists; the only additions are
  the reasons `room-abuse`, `origin` and `auth`.
- Frame kinds: `ROOM_OPEN` 7, `ROOM_JOIN` 8, `ROOM_PEER` 9, `ROOM_ERROR` 10,
  `CHALLENGE` 11, `AUTH` 12. `ROOM_ERROR` reasons: unknown 1, taken 2,
  expired 3.
- Room code: exactly 8 bytes from the canonical Crockford alphabet
  `0123456789ABCDEFGHJKMNPQRSTVWXYZ`; anything else is a bad frame.
- Room limits: lifetime 2 minutes, 64 KiB of payload through the room
  exception, 3 failed joins close the session, total open rooms default
  256 and at least the allow-list size.
- AUTH signed message: `"pastevia-relay-auth-v1" || 0x00 || nonce(32) ||
  origin`, `origin` the configured `-web-origin` bytes; signature ECDSA
  P-256 SHA-256 as 64 bytes `r || s` (big-endian, 32 each).
- CSP, exactly: `default-src 'none'; script-src 'self' 'wasm-unsafe-eval';
  style-src 'self'; font-src 'none'; img-src 'self'; connect-src 'self';
  base-uri 'none'; form-action 'none'; frame-ancestors 'none'`, plus
  `X-Content-Type-Options: nosniff` and `Referrer-Policy: no-referrer`, on
  every response of the web listener.
- No commits before phase 7 of `/dev`: each task ends with
  `.claude/skills/dev/scripts/task-done-checked`, not `git commit`.
- Markdown is formatted with `pnpm exec biome format --write <file>` and
  diffed: whitespace changes only.

## Review Focus

1. A room member whose session is replaced (same id reconnects) must not
   keep the send exception: the new session sends to the other member and
   gets `NACK undeliverable`. Test in Task 2.
2. A browser sending a text WebSocket message, or a binary message larger
   than `MaxFrame`, is closed as `bad-frame`, not served. Test in Task 5.
3. A request for `/../relay.key` or `/%2e%2e/x` (path traversal) gets 404
   and never reads outside `-web-root`. Test in Task 4.
4. Two `Origin` headers, or an `Origin` with a trailing slash, are
   refused. Test in Task 4.
5. A browser that never sends AUTH is closed at the handshake deadline and
   frees its per-IP slot. Test in Task 5.

---

### Task 1: Room and auth frames, empty HELLO

**Files:**

- Modify: `relay/frame.go`
- Test: `relay/frame_test.go`

**Interfaces:**

- Produces:
  - constants `kindRoomOpen`, `kindRoomJoin`, `kindRoomPeer`,
    `kindRoomError`, `kindChallenge`, `kindAuth`, `roomUnknown`,
    `roomTaken`, `roomExpired` with the values in Global Constraints.
  - `func parseRoomCode(body []byte, kind byte) (string, error)`: body is
    `kind || 8 code bytes`; returns the code or `errBadFrame`.
  - `func roomPeerFrame(id deviceID) []byte`, `func roomErrorFrame(reason byte) []byte`.
  - `func challengeFrame(nonce [32]byte) []byte`.
  - `func parseAuth(body []byte) (cert []byte, sig [64]byte, err error)`:
    body is `kindAuth || cert DER || sig(64)`; cert must be at least 1
    byte.
  - `func authMessage(nonce [32]byte, origin string) []byte`.

- [ ] **Step 1: Write the failing tests**
  - `TestParseHello`: move `helloBody()` from `bad` to good:
    `parseHello(helloBody(), 64)` returns an empty set and nil.
  - `TestParseRoomCode`: `"0123ABCZ"` and `"ZZZZZZZZ"` parse for both
    `kindRoomOpen` and `kindRoomJoin`; refused with `errBadFrame`: 7 or 9
    bytes, lower case `"0123abcz"`, each of `I L O U`, a wrong kind byte.
  - `TestRoomFrameLayout`: `roomPeerFrame(id(7))` is `9 || 32 bytes`;
    `roomErrorFrame(roomTaken)` is `[]byte{10, 2}`;
    `challengeFrame(n)` is `11 || n`.
  - `TestParseAuth`: `12 || cert || sig` splits at the last 64 bytes;
    refused: body of 65 bytes or fewer, wrong kind.
  - `TestAuthMessageStartsWithLabel`: for a nonce of 32 bytes `0x20` and
    origin `https://relay.test`, the message equals
    `"pastevia-relay-auth-v1\x00" + 32×0x20 + "https://relay.test"`, and
    its first 64 bytes are not all `0x20` (C4).

- [ ] **Step 2: Run** `go test -run 'Parse|Room|Auth' ./...` in `relay/`.
      Expected: FAIL, undefined names.

- [ ] **Step 3: Implement** the names above in `relay/frame.go`; in
      `parseHello` drop the `len(ids) == 0` refusal only.

- [ ] **Step 4: Run** `go test ./...` in `relay/`. Expected: `ok`.

- [ ] **Step 5:** `task-done-checked <plan> 1 <BASE> -- go test ./...`
      (run from `relay/`).

### Task 2: Rooms on the session

**Files:**

- Create: `relay/room.go`
- Modify: `relay/server.go` (`session`, `Server`, `read`, `route`,
  `unregister`), `relay/limits.go`, `relay/main.go`
- Test: `relay/room_test.go`, `relay/log_test.go` (reason list)

**Interfaces:**

- Consumes: Task 1 frames.
- Produces:
  - `Limits` gains `MaxRooms int` (default 256), `RoomTTL time.Duration`
    (2 minutes), `RoomBytes int` (65536), `RoomFails int` (3).
  - `type room struct { code string; opener, joiner *session; bytes int; timer *time.Timer }`.
  - `session` gains `room *room` (guarded by `Server.mu`) and `fails int`
    (read goroutine only).
  - `func (s *Server) openRoom(sess *session, code string)`,
    `func (s *Server) joinRoom(sess *session, code string) error`
    (returns `errRoomAbuse` at the `RoomFails`-th failure),
    `func (s *Server) endRoom(r *room)` (idempotent; sends
    `roomErrorFrame(roomExpired)` to each member still in the room).
  - `func roomCap(base, allowed int) int` returns `max(base, allowed)`;
    `run` sets `lim.MaxRooms = roomCap(lim.MaxRooms, len(allow))` when
    `-allow` is set.

Behavior (spec "Rooms"):

- `ROOM_OPEN`: a session already in a room ends that room first. An open
  code gets `ROOM_ERROR taken` and the first room stays; at `MaxRooms`
  open rooms, `taken`. Otherwise the room is created with an
  `AfterFunc(RoomTTL, endRoom)` timer.
- `ROOM_JOIN`: unknown code is `unknown`; a room with a joiner, the
  opener's own room, or a session already in a room is `taken`; each of
  these counts one failure. Success sets the joiner and sends `ROOM_PEER`
  with the other id to each member.
- `route`: when the normal check refuses, the send is still delivered if
  `from.room` has a joiner and `from` and `s.routes[to]` are its two
  members (pointer equality). Payload bytes count against `RoomBytes`;
  the send that passes it ends the room and is answered
  `NACK undeliverable`.
- A member session that closes ends its room.

- [ ] **Step 1: Write the failing tests** in `relay/room_test.go`, with a
      helper `roomLimits()` (= `fastLimits()` with `RoomTTL` 200 ms) and
      clients that send empty HELLO:
  - `TestRoomPairsTwoStrangers`: A opens `"AAAAAAAA"`, B joins; A gets
    `roomPeerFrame(B)`, B gets `roomPeerFrame(A)`; B sends 100 bytes to A
    and A receives `deliverFrame(B, payload)`, and back.
  - `TestRoomDuplicateOpenKeepsFirst`: C opening the same code gets
    `[]byte{10, 2}`; B's join still pairs with A.
  - `TestRoomSecondJoinTaken`: after B joined, C's join gets `taken`.
  - `TestRoomUnknownJoin`: `unknown`.
  - `TestRoomThreeFailedJoinsClose`: three failed joins, then the
    session is closed and the log has reason `room-abuse`.
  - `TestRoomExpires`: after `RoomTTL`, both members get
    `[]byte{10, 3}` and a send between them gets `NACK undeliverable`.
  - `TestRoomOpenerCloseEndsRoom`: A closes; B gets `expired`.
  - `TestRoomByteCap`: with `RoomBytes` 1000, sends of 600 then 600:
    the first is delivered, the second answers `NACK undeliverable`
    and both members get `expired`.
  - `TestRoomExceptionNotInherited`: B's id reconnects (replacing B);
    the new session's send to A gets `NACK undeliverable`.
  - `TestRoomCap`: with `MaxRooms` 1, a second opener gets `taken`.
  - `TestEmptyHelloCannotRouteOutsideRoom`: a session with empty HELLO
    sending to a listed peer gets `NACK undeliverable`.
  - `TestRoomCapAtLeastAllowList`: `roomCap(256, 300) == 300`,
    `roomCap(256, 10) == 256`.
  - `TestRoomFrameBadCodeCloses`: `ROOM_OPEN` with 7 code bytes closes as
    `bad-frame`.
  - In `log_test.go`, add `room-abuse`, `origin`, `auth` to `logReasons`.

- [ ] **Step 2: Run** `go test -run Room ./...`. Expected: FAIL.

- [ ] **Step 3: Implement** `relay/room.go` and the `read`/`route`/`unregister`
      hooks. `endRoom` takes `s.mu` itself; call sites hold no lock.

- [ ] **Step 4: Run** `go test -race ./...`. Expected: `ok`, no race report.

- [ ] **Step 5:** `task-done-checked <plan> 2 <BASE> -- go test -race ./...`.

### Task 3: Sessions over a `link`

No behavior change: prepares the WebSocket session.

**Files:**

- Create: `relay/link.go`
- Modify: `relay/server.go`
- Test: `relay/link_test.go`

**Interfaces:**

- Produces:
  - `type link interface { read(max int, deadline time.Time) ([]byte, error); write(body []byte, deadline time.Time) error; close() error }`.
  - `type tcpLink struct{ conn net.Conn }` using `readFrame`/`writeFrame`.
  - `func (s *Server) serve(id deviceID, l link)`: the part of `handle`
    from the allow-list check to `"closed"`, reading HELLO with the
    handshake deadline. `handle` keeps the TLS steps and calls it.
  - `session.conn` becomes `session.link`.

- [ ] **Step 1: Write the failing test** `TestTCPLinkDeadline`: a
      `tcpLink` over `net.Pipe` with a past deadline returns an error that
      `s.reason` maps to `"timeout"`.
- [ ] **Step 2: Run** `go test -run TCPLink ./...`. Expected: FAIL.
- [ ] **Step 3: Implement** the refactor.
- [ ] **Step 4: Run** `go test -race ./...`. Expected: `ok`, every
      existing test unchanged.
- [ ] **Step 5:** `task-done-checked <plan> 3 <BASE> -- go test -race ./...`.

### Task 4: Web listener, files and origin

**Files:**

- Create: `relay/web.go`
- Modify: `relay/main.go`, `relay/go.mod`, `relay/go.sum`,
  `relay/Dockerfile` (`COPY go.mod go.sum *.go ./`)
- Test: `relay/web_test.go`, `relay/main_test.go`

**Interfaces:**

- Consumes: `Server.track`/`untrack`.
- Produces:
  - `type webConfig struct { origin string; root *os.Root }`.
  - `func parseOrigin(raw string) (string, error)`: accepts
    `https://host[:port]` only (no path other than empty, no query,
    fragment or user info); returns it unchanged.
  - `func (s *Server) webHandler(cfg webConfig) http.Handler`: sets the
    Global Constraints headers on every response; `GET`/`HEAD` only
    (else 405); `/` serves `index.html`; files through `cfg.root`
    (`os.Root`, so no path leaves the directory); a directory or missing
    file is 404 with no listing; `/v1/ws` goes to `s.webSocket` (Task 5;
    in this task a stub answering 501).
  - `func (s *Server) limitListener(ln net.Listener) net.Listener`: each
    accepted conn passes `s.track` or is closed with the reason logged;
    its `Close` calls `s.untrack` once.
  - `run` flags `-web`, `-web-cert`, `-web-key`, `-web-root`,
    `-web-origin`. `-web` without all four others, any of the four
    without `-web`, a bad origin or a `-web-root` that is not a directory
    exits 2. The web server: TLS 1.3 minimum, no client certificate,
    `ReadHeaderTimeout` = `lim.Handshake`, served on `limitListener`.

- [ ] **Step 1: Add the dependency:** `go get github.com/coder/websocket@v1.8.16`
      in `relay/`. Expected: `go.mod` lists it; `go.sum` created.
- [ ] **Step 2: Write the failing tests:**
  - `TestParseOrigin`: accepts `https://relay.test`,
    `https://relay.test:8443`; refuses `http://relay.test`,
    `https://relay.test/`, `https://relay.test/x`, `https://u@relay.test`,
    `https://relay.test?a`, `relay.test`, empty.
  - `TestWebServesFilesWithHeaders`: a temp root with `index.html` and
    `app.js`; `GET /` returns the index bytes and the exact CSP, `nosniff`
    and `no-referrer`; `GET /app.js` returns its bytes.
  - `TestWebNoListingNoTraversal`: `GET /sub/` (a directory) 404;
    `GET /missing` 404; `GET /../relay.key` and `GET /%2e%2e/x` 404 with
    a file `relay.key` placed beside the root; headers present on 404.
  - `TestWebMethods`: `POST /` 405.
  - `TestWebSharesConnLimits`: with `MaxPerIP` 1, a TCP device session
    open makes a web connection from the same IP refused, and closing it
    frees the slot.
  - `TestRunWebFlags` in `main_test.go`: each invalid combination above
    exits 2 with a message naming the flag; a valid set serves
    `GET /` over HTTPS with the test certificate.
- [ ] **Step 3: Run** `go test -run 'Web|Origin' ./...`. Expected: FAIL.
- [ ] **Step 4: Implement.**
- [ ] **Step 5: Run** `go test -race ./...`. Expected: `ok`.
- [ ] **Step 6:** `task-done-checked <plan> 4 <BASE> -- go test -race ./...`.

### Task 5: Browser sessions over WebSocket

**Files:**

- Modify: `relay/web.go`, `relay/link.go`
- Test: `relay/web_test.go`

**Interfaces:**

- Consumes: Task 1 `challengeFrame`, `parseAuth`, `authMessage`; Task 3
  `link`, `serve`; Task 4 `webConfig`.
- Produces:
  - `type wsLink struct{ conn *websocket.Conn }`: one binary message is
    one frame body; `read` refuses a text message or a body of 0 or more
    than `max` bytes with `errBadFrame` (`SetReadLimit(max)`); deadlines
    through `context.WithDeadline`; `context.DeadlineExceeded` maps to
    `"timeout"` in `s.reason`.
  - `func (s *Server) webSocket(cfg webConfig) http.HandlerFunc`: the
    request must carry exactly one `Origin` header equal to `cfg.origin`,
    else 403 and log `rejected` reason `origin`; then
    `websocket.Accept` with `InsecureSkipVerify: true` (the origin check
    is ours); send `challengeFrame` of 32 bytes from `crypto/rand`; read
    AUTH within `lim.Handshake`; `verifyDeviceCert` on the cert,
    `ecdsa.Verify` of `sha256(authMessage(nonce, cfg.origin))` with the
    64-byte `r || s`; failure logs `rejected` reason `auth` and closes;
    success calls `s.serve(sha256(cert), wsLink)`.

- [ ] **Step 1: Write the failing tests** with a helper
      `webClient(t, url, origin, key)` that dials `wss://…/v1/ws` trusting
      the test certificate, reads CHALLENGE and answers AUTH:
  - `TestWebSessionRoutesToTCP`: a web device and a TCP device list each
    other; ciphertext goes both ways (`deliverFrame` bytes equal).
  - `TestWebSessionRooms`: a web joiner and a TCP opener pair through a
    room.
  - `TestWebOriginRefused`: missing, other, trailing-slash and doubled
    `Origin` each get 403 and no upgrade; log reason `origin`.
  - `TestWebAuthRefused`: signature by another key, signature over the
    nonce without the label, an RSA or P-384 certificate, a truncated
    AUTH, and a frame other than AUTH first each close the session with
    log reason `auth` (or `bad-frame` for the wrong kind).
  - `TestWebAuthUsesConfiguredOrigin`: a signature over the nonce with
    origin `https://evil.test` is refused although the request `Origin`
    header is the configured one.
  - `TestWebAllowList`: an unlisted web device is refused with reason
    `not-allowed` after AUTH.
  - `TestWebBadMessages`: a text message, and a binary message of
    `MaxFrame + 1` bytes, close the session as `bad-frame`.
  - `TestWebAuthDeadline`: no AUTH within `Handshake` (set to 200 ms)
    closes the connection, and a new connection from the same IP with
    `MaxPerIP` 1 is accepted afterwards.
  - `TestLogsCarryNoPayload` gains a web session run through the same
    log checker.
- [ ] **Step 2: Run** `go test -run Web ./...`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `go test -race ./...`. Expected: `ok`.
- [ ] **Step 5:** `task-done-checked <plan> 5 <BASE> -- go test -race ./...`.

### Task 6: README and gates

**Files:**

- Modify: `relay/README.md` (Thai, like the rest of the file)

- [ ] **Step 1:** Under "ตัวเลือก" add the five `-web` flags, that
      `-web-root` must hold only the built web client, that the listener
      must not sit behind a TLS-terminating proxy (accepted risk in the
      spec), and the rooms limits. Under "ข้อจำกัด" add that the web client
      files come in PV-30d.
- [ ] **Step 2: Run each gate in `relay/` and read its output:**
  - `gofmt -l .` prints nothing.
  - `go vet ./...` exits 0.
  - `go test -coverprofile=cover.out ./...` then
    `go tool cover -func=cover.out`: total at least 95.0 %.
- [ ] **Step 3:** `pnpm exec biome format --write relay/README.md`, then
      `git diff relay/README.md`: the formatter changed whitespace only. Run
      `pnpm lint` from the repo root. Expected: no errors.
- [ ] **Step 4:** `task-done-checked <plan> 6 <BASE> -- go test -coverprofile=cover.out ./...`.
