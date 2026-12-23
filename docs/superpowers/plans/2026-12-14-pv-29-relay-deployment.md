# PV-29 Self-hosted Relay Deployment Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make the Go relay deployable by a self-hoster: a device allow-list,
tunable limits, a health check, a secret-free container image and a README.

**Architecture:** All code stays in `relay/` (package `main`, standard
library only). The allow-list is a `map[deviceID]struct{}` on `Server`,
checked right after the TLS handshake. `run` gains flags; health is a
separate loopback HTTP listener; the image is a multi-stage build to
`scratch`.

**Tech Stack:** Go 1.27.4 (stdlib), Docker/Podman (`Dockerfile`), Biome for
Markdown.

**Spec:** `docs/superpowers/specs/2026-12-14-pv-29-relay-deployment-design.md`

## Global Constraints

- No comments in code, Dockerfile or `.dockerignore` (AGENTS.md).
- Go standard library only; no new module dependency.
- `relay/` coverage from `go test -coverprofile=cover.out ./...` stays ≥ 95 %.
- Go gates: `gofmt -l .` prints nothing, `go vet ./...` exits 0.
- Device id and pin: lowercase hex of SHA-256 over DER, 64 characters.
- Log lines stay inside the allow-list in `log_test.go`; new keys are only
  `device` (64 hex, only on `rejected` with `reason` `not-allowed`) and
  `pin` (64 hex, only on `listening`).
- Defaults: `-addr :47400`, `-max-conns 1024`, `-max-per-ip 16`,
  `-rate 2097152`, `-burst 4194304`, `-allow` off, `-health` off.
- No commits before phase 7 of `/dev`: each task ends with
  `.claude/skills/dev/scripts/task-done-checked`, not `git commit`.
- Markdown files are formatted with `pnpm exec biome format --write <file>`
  and diffed: whitespace changes only.

## Review Focus

1. An allow-list edited on Windows (CRLF line ends, UTF-8 BOM at the start)
   must load the same ids as the LF file. Test in Task 1.
2. A duplicated id in the allow-list is accepted, not an error. Test in
   Task 1.
3. A key file the container user cannot read stops the relay with exit 2
   and a message naming the path (existing `"unreadable"` case covers the
   message; the README covers ownership in Task 5).
4. `-health` given an address already in use exits 2 and does not leave the
   relay port open. Test in Task 4.
5. A device refused by the allow-list must not count against the per-IP
   slot after it is closed (it goes through the same `untrack`). Test in
   Task 2: after a refusal, a listed device from the same IP with
   `MaxPerIP: 1` still connects.

---

### Task 1: Allow-list file parser

**Files:**

- Create: `relay/allow.go`
- Test: `relay/allow_test.go`

**Interfaces:**

- Produces: `func loadAllow(path string) (map[deviceID]struct{}, error)`

- [ ] **Step 1: Write the failing tests** in `relay/allow_test.go`, each
      writing a temp file and calling `loadAllow`:
  - `TestLoadAllowAcceptsIdsNamesAndBlankLines`: lines
    `"<id1 upper case> laptop"`, `""`, `"<id2>"`, `"<id2>"` (duplicate),
    with CRLF line ends and a leading `"\ufeff"` → map has exactly id1 and
    id2 (lowercase decoded).
  - `TestLoadAllowRefuses`: table, each case's error message contains the
    want text: short id on line 2 → `"line 2"`; non-hex 64 chars on line 1
    → `"line 1"`; empty file → `"no device"`; only blank lines →
    `"no device"`; missing file → the file path.
- [ ] **Step 2:** `go test -run TestLoadAllow ./...` → FAIL, `loadAllow`
      undefined.
- [ ] **Step 3: Implement `loadAllow`**: read the file, strip a leading
      UTF-8 BOM, split on `"\n"`, `strings.Fields` each line, skip empty,
      `hex.DecodeString(strings.ToLower(field[0]))` must give 32 bytes, else
      `fmt.Errorf("%s: line %d: want a 64-character hex device id", path, n)`.
      No id at all → `fmt.Errorf("%s: no device id", path)`.
- [ ] **Step 4:** `go test -run TestLoadAllow ./...` → PASS.
- [ ] **Step 5:** close with `task-done-checked` running
      `go test ./...`.

### Task 2: Enforce the allow-list and log the pin

**Files:**

- Modify: `relay/server.go` (`Server` struct, `NewServer`, `Serve`,
  `handle`)
- Modify: `relay/log_test.go` (allowed keys, reason, shapes)
- Modify: `relay/client_test.go` (`startServer` helper)
- Test: `relay/allow_test.go`

**Interfaces:**

- Consumes: `loadAllow` (Task 1) is not called here; tests build the map.
- Produces: field `allow map[deviceID]struct{}` on `Server` (nil = open),
  set by `run` after `NewServer`; field `pin string` set in `NewServer`
  from `cert.Certificate[0]`; test helper
  `startServerAllow(t *testing.T, lim Limits, allow map[deviceID]struct{}) (string, [32]byte, *syncBuffer)`
  with `startServer` calling it with `nil`.

- [ ] **Step 1: Write the failing tests** in `relay/allow_test.go`:
  - `TestListedDeviceIsRouted`: allow-list holds both certs of `pair`;
    A sends to B, B gets `deliverFrame(a.id(), payload)`.
  - `TestUnlistedDeviceClosedBeforeHello`: allow-list holds only A's id;
    B dials, sends HELLO naming A → `b.closed(t)` is true, and the log has
    a line with `msg` `rejected`, `reason` `not-allowed`, `device` equal to
    `hex.EncodeToString(b.id()[:])`. This is the control: the same B with
    no allow-list completes HELLO in `TestTwoPeersExchangeCiphertext`, so
    removing the check fails this test.
  - `TestRefusalFreesIPSlot`: `MaxPerIP: 1`, allow-list holds A only; B
    is refused, then A connects and gets a PONG for a PING.
  - `TestListeningLogsPin`: the `listening` line's `pin` equals
    `hex.EncodeToString` of the pin `startServer` returns.
  - In `log_test.go`: add a case to `TestLogCheckerBites` for `device` on a
    `closed` line and for a 63-character `pin`, both must be refused.
- [ ] **Step 2:** `go test ./...` → FAIL (helper undefined, fields
      missing).
- [ ] **Step 3: Implement.** In `handle`, after computing `id` and before
      the `connected` log: if `s.allow != nil` and `id` is not in it, log
      `rejected` with `reason` `not-allowed` and `device` `hex.EncodeToString(id[:])`,
      then return. In `Serve`, add `"pin", s.pin` to the `listening` line.
      Extend `logKeys`, `logReasons` and `checkLogLine` per Global Constraints.
- [ ] **Step 4:** `go test ./...` → PASS, including
      `TestLogsCarryNoPayload`.
- [ ] **Step 5:** `task-done-checked` with `go test ./...`.

### Task 3: Flags for allow-list and limits

**Files:**

- Modify: `relay/main.go`
- Test: `relay/main_test.go`

**Interfaces:**

- Consumes: `loadAllow` (Task 1), `Server.allow` (Task 2).
- Produces: flags `-allow`, `-max-conns`, `-max-per-ip`, `-rate`,
  `-burst` with the defaults in Global Constraints, overwriting
  `MaxConns`, `MaxPerIP`, `Refill`, `Burst` of `DefaultLimits()`.

- [ ] **Step 1: Write the failing tests** in `relay/main_test.go`:
  - Extend `TestRunBadArgs` cases: `-max-conns 0` → `"-max-conns"`;
    `-max-per-ip -1` → `"-max-per-ip"`; `-rate x` → `"rate"`;
    `-burst 0` → `"-burst"`; `-allow <missing path>` → the path.
  - `TestRunAppliesAllowList`: write an allow file holding only client
    A's id, start `run` with `-allow`; A completes HELLO and gets PONG; a
    second client B is closed. Needs a helper that starts `run` and
    returns its address, factored out of `TestRunServesWithPemFiles`.
  - `TestRunAppliesPerIPFlag`: `run` with `-max-per-ip 1`; one client
    connected; a second dial from loopback is refused (`refused` helper).
- [ ] **Step 2:** `go test -run TestRun ./...` → FAIL.
- [ ] **Step 3: Implement** in `run`: `fs.Int` for the four numbers, check
      each `> 0` and fail with `fmt.Errorf("-%s must be a positive integer", name)`;
      if `-allow` is set, call `loadAllow` before `net.Listen`, fail on error,
      set `srv.allow`.
- [ ] **Step 4:** `go test ./...` → PASS.
- [ ] **Step 5:** `task-done-checked` with `go test ./...`.

### Task 4: Health endpoint and probe

**Files:**

- Create: `relay/health.go`
- Modify: `relay/main.go`
- Test: `relay/health_test.go`

**Interfaces:**

- Produces: `func probe(url string, stderr io.Writer) int` (0 on HTTP 200
  within 3 s, else 1); `func healthHandler() http.Handler` (`GET /healthz`
  → 200 `ok`, other paths 404); flags `-health <addr>` and `-probe <url>`.
  `-probe` is checked first in `run` and returns `probe(...)` without
  needing `-cert`/`-key`.

- [ ] **Step 1: Write the failing tests** in `relay/health_test.go`:
  - `TestHealthHandler`: `httptest` recorder, `/healthz` → 200 body `ok`;
    `/` → 404.
  - `TestRunHealthAndProbe`: `run` with `-health 127.0.0.1:0` is not
    usable (port unknown), so bind a free port first (`net.Listen` then
    close, take the port), start `run` with `-health` on it, wait for
    ready, then `run([]string{"-probe", "http://<addr>/healthz"}, ...)`
    → 0.
  - `TestProbeFails`: probe a closed port → 1 and stderr non-empty; probe
    an `httptest.Server` answering 500 → 1.
  - `TestRunHealthAddressInUse`: hold a listener, `run` with `-health` on
    its address → exit 2, message contains the address, and `ready`
    is never called (the relay listener is closed before it).
- [ ] **Step 2:** `go test ./...` → FAIL.
- [ ] **Step 3: Implement.** In `run`, after the relay listener is bound and
      before `ready`, if `-health` is set, `net.Listen` it; on error close the
      relay listener and fail with exit 2; else serve `healthHandler()` on it
      in a goroutine with `http.Server{ReadHeaderTimeout: 5 * time.Second}`.
      `probe` uses `http.Client{Timeout: 3 * time.Second}`.
- [ ] **Step 4:** `go test ./...` → PASS; `go test -coverprofile=cover.out ./...`
      then `go tool cover -func=cover.out` → total ≥ 95 %.
- [ ] **Step 5:** `task-done-checked` with `go test ./...`.

### Task 5: Image and README

**Files:**

- Create: `relay/Dockerfile`, `relay/.dockerignore`, `relay/README.md`
- Modify: `README.md` (project structure: add the `relay/` line linking to
  `relay/README.md`)

**Interfaces:**

- Consumes: flags from Tasks 3 and 4; `listening` log `pin` and
  `rejected` `device` from Task 2.

- [ ] **Step 1: Dockerfile** per spec "Image": build stage `golang:1.27`,
      `WORKDIR /src`, `COPY go.mod *.go ./`, `RUN CGO_ENABLED=0 go build -trimpath -o /relay .`
      (test files are copied but not built into the binary); final
      `FROM scratch`, `COPY --from=build /relay /relay`, `USER 65532:65532`,
      `EXPOSE 47400`, `HEALTHCHECK --interval=30s --timeout=5s CMD ["/relay", "-probe", "http://127.0.0.1:47401/healthz"]`,
      `ENTRYPOINT ["/relay"]`,
      `CMD ["-cert", "/config/relay.crt", "-key", "/config/relay.key", "-health", "127.0.0.1:47401"]`.
- [ ] **Step 2: `.dockerignore`**: `*` then `!go.mod` and `!*.go`.
- [ ] **Step 3: `relay/README.md`** in Thai, sections in the spec's order
      ("README"). Includes: `openssl ecparam -name prime256v1 -genkey` /
      `openssl req -x509` commands for a P-256 cert; `chown 65532:65532` and
      `chmod 600` on the key, `644` on cert and allow-list; `docker build -t pastevia-relay relay`;
      `docker run -d --name pastevia-relay -p 47400:47400 -v "$PWD/config:/config:ro" pastevia-relay`;
      reading `pin` and `device` with `docker logs`; restart with the full
      argument list plus `-allow /config/allow.txt`;
      `docker inspect --format '{{.State.Health.Status}}' pastevia-relay`;
      the flags table; firewall TCP 47400; Podman notes (`--format docker` at
      build, `--network host` for rootless so the source IP is real, and the
      `:Z` volume suffix on SELinux hosts); limits (no reload, ids and timing
      visible to the operator, relay sees no content).
- [ ] **Step 4:** `pnpm exec biome format --write relay/README.md README.md`
      and diff: whitespace only. `pnpm lint` → no errors.
- [ ] **Step 5: Run the README on WSL2 Podman** from a clean temp directory,
      following it literally (`wsl -d Ubuntu-24.04`, repo at
      `/mnt/c/Users/Weerapat/Projects/MYAPP/pastevia`). Record each command
      and its output for Task 6: image builds; container `healthy` within
      60 s; `listening` shows a `pin` equal to
      `openssl x509 -in relay.crt -outform der | sha256sum`; a Go test client
      or second container presenting an unlisted cert produces a `device`
      line; after adding it and restarting, it connects. Any README step that
      fails is fixed in the README and re-run.
- [ ] **Step 6: No secret in the image.** Put a dummy `relay.key`
      (`openssl ecparam ... -genkey`) in `relay/`, build, then
      `podman image save pastevia-relay -o /tmp/img.tar`, extract every layer
      and `grep -r "PRIVATE KEY"` and `find -name relay.key` → no match.
      Control: build from a temp copy whose Dockerfile adds `COPY . /ctx` to
      the final stage and has no `.dockerignore` → the same search finds it.
      Delete the dummy key afterwards and confirm `git status` does not list
      it.
- [ ] **Step 7:** `task-done-checked` with `go test ./...`.

### Task 6: Verification record

**Files:**

- Create: `docs/verification/PV-29.md`

- [ ] **Step 1:** Write it in the shape of `docs/verification/PV-28.md`:
      what was built, acceptance table (deploy per README on WSL2 Podman —
      pass per the user's decision, noting it is not a server; no secret in
      the image with the control; results and limits recorded), controls,
      gates table with each command and the result line read from its output,
      limits (WSL2 not a server; rootless Podman network mode used and the
      source IP the log showed; no reload; Docker itself not run; app to
      container connection not run by the agent).
- [ ] **Step 2:** Biome format and diff; `pnpm lint` → pass.
- [ ] **Step 3:** Run every gate in AGENTS.md (`pnpm lint`, `pnpm test`,
      `pnpm build`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
      `cargo test`, `cargo cov`, `gofmt -l .`, `go vet ./...`,
      `go test -coverprofile=cover.out ./...`, `go tool cover -func=cover.out`)
      and copy the real result lines into the gates table.
