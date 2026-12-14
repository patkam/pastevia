# PV-29 — Self-hosted relay deployment (design)

Date: 2026-12-14. Size: a project. Requirement: FR-10. Depends on PV-28
(the app talks to the relay). Builds on the Go relay of PV-26 in `relay/`.

## Intent

The relay runs today only as `go run . -cert relay.crt -key relay.key` on a
developer machine, with every limit fixed in code, and anyone who makes a
P-256 certificate can use it as a free pipe between their own devices
(PV-26 and PV-28 recorded this risk for PV-29). Notion PV-29 asks for a
container, a healthcheck, config, rate limits and docs, with three
acceptance criteria:

1. A person can deploy the relay by following the README.
2. No secret is in the image.
3. Real test results and limits are recorded.

## Goals

- `relay/Dockerfile`: a multi-stage build to a `scratch` image that runs as
  a non-root user and holds only the relay binary.
- A device allow-list: with `-allow <file>`, the relay refuses every device
  whose id is not in the file. Without `-allow` it behaves as today.
- The relay logs the full id of a refused device, so the operator can copy
  it into the file (the app does not show its own id).
- The relay logs its own certificate pin at start, the value the app's
  relay setting needs.
- Flags for the limits an operator tunes: connections, connections per IP,
  rate and burst.
- A loopback HTTP health endpoint and a probe mode of the same binary, used
  by the image's `HEALTHCHECK`.
- `relay/README.md` (Thai, like the root README): make a certificate, build
  the image, run it, read the pin, fill the allow-list, check health. The
  root README links to it.
- `docs/verification/PV-29.md` with the acceptance table, gates and limits.

## Non-goals

- No change to the app (Rust or UI) and no change to the wire protocol.
- No operator token or registration (approach B below).
- No config file format beyond the allow-list; no environment variables.
- No reload of the allow-list while running: a change needs a restart.
- No compose file, Kubernetes manifest, published image or CI job for the
  image.
- No store-and-forward, metrics endpoint or multiple instances (as PV-26).

## Anti-goals

- A private key, certificate or allow-list baked into the image.
- A health check that opens connections to the mTLS port (log noise, and it
  uses the per-IP quota).
- An allow-list that fails open: a file that cannot be read or parsed stops
  the relay at start, and an empty list refuses everyone.

## Constraints

- AGENTS.md: no comments in code or config files (the Dockerfile and
  `.dockerignore` included); coverage of `relay/` stays at or above 95 %;
  `gofmt -l .`, `go vet ./...`, `go test -coverprofile` are the Go gates.
- Go standard library only (the relay has no dependencies today).
- This machine has no Docker. WSL2 Ubuntu 24.04 has Podman 4.9.3; the image
  is built and run there. That is Linux under WSL2, not a Linux server, and
  the verification doc says so.
- Device id = SHA-256 of the device's DER certificate, as the relay already
  computes it (`server.go`, `handle`), shown as 64 lowercase hex characters.

## Approaches

Access control (the user picked A):

- **A. Allow-list on the relay.** The operator lists device ids in a file.
  No app or protocol change. Adding a device means editing the file and
  restarting the relay.
- B. Operator token. The relay hands out a token that the app sends in
  HELLO. Changes the protocol, the Rust client, the UI and the relay.
- C. Nothing now. Deploy only, keep the free-pipe risk.

Getting a device id (the user picked 1a):

- **1a. Log the full id on refusal.** No app change; the operator reads the
  log once per new device.
- 1b. Show the id in the app's relay settings. Needs IPC, UI, i18n and tests
  in Rust and TypeScript.

Health check (the user picked 2a):

- **2a. Loopback HTTP endpoint and a `-probe` mode.** The image has no curl,
  so the binary probes itself. The mTLS port is not touched.
- 2b. TCP connect to the relay port. Less code, but a failed-handshake log
  line every interval and a per-IP slot used.

Config (the user picked 3a):

- **3a. Flags only.** Passed after the image name in `docker run`.
- 3b. A config file. Needs a parser and possibly a dependency.

## Design

### Flags

| Flag          | Default     | Meaning                                         |
| ------------- | ----------- | ----------------------------------------------- |
| `-addr`       | `:47400`    | listen address (unchanged)                      |
| `-cert`       | required    | server certificate PEM (unchanged)              |
| `-key`        | required    | server private key PEM (unchanged)              |
| `-allow`      | empty (off) | allow-list file                                 |
| `-max-conns`  | `1024`      | open connections in total                       |
| `-max-per-ip` | `16`        | open connections per source IP                  |
| `-rate`       | `2097152`   | refill bytes per second per connection          |
| `-burst`      | `4194304`   | bucket size in bytes per connection             |
| `-health`     | empty (off) | address of the HTTP health listener             |
| `-probe`      | empty       | probe mode: GET this URL, exit 0 on 200, else 1 |

Defaults equal `DefaultLimits()`; the flags overwrite those four fields.
Each of the four numbers must be a positive integer, else exit 2 with a
message naming the flag. `-probe` runs alone: it needs no other flag and
starts no server. Other limits stay constants.

### Allow-list file

- UTF-8 text, one device per line. The first whitespace-separated field is
  the id: exactly 64 hex characters, either case, stored lowercase. The rest
  of the line is ignored, so an operator can write a name after the id.
- Blank lines are skipped.
- Any other line (wrong length, not hex) stops the relay at start with exit
  2 and the line number. A file that cannot be read does the same. A file
  with no id loads as an empty list that refuses every device, so a first
  run can log the ids to add (changed during Task 5: the first version
  stopped on an empty file, which left no way to learn the first id).
- Check point: right after the TLS handshake, where `handle` computes the
  id. A device not in the list is closed before HELLO and logged as
  `rejected` with `reason` `not-allowed` and `device` set to the full id.
  Only the connecting device is checked; the peer ids in HELLO are not (a
  peer that is not listed cannot connect, so nothing reaches it).
- Without `-allow` the check is skipped and the log is unchanged.

### Pin at start

The `listening` log line gains `pin`: lowercase hex SHA-256 of the leaf
certificate the relay serves (`cert.Certificate[0]`), the value the app's
relay setting expects.

### Health

- `-health 127.0.0.1:47401` starts an HTTP server that answers
  `GET /healthz` with 200 and `ok`. Other paths: 404. It starts after the
  relay port is bound, so a 200 means the process is up and listening.
- If the health address cannot be bound, the relay exits 2 at start.
- `-probe http://127.0.0.1:47401/healthz` makes one GET with a 3 s timeout
  and exits 0 on 200, 1 otherwise, printing the error to stderr.

### Image

- Build stage `golang:1.27`: copy `go.mod` and the non-test `*.go` files,
  build with `CGO_ENABLED=0` and `-trimpath`.
- Final stage `scratch`: the binary at `/relay` only, `USER 65532:65532`,
  `EXPOSE 47400`, `ENTRYPOINT ["/relay"]`, default `CMD` with
  `-cert /config/relay.crt -key /config/relay.key -health 127.0.0.1:47401`,
  `HEALTHCHECK` calling `/relay -probe http://127.0.0.1:47401/healthz`.
- `relay/.dockerignore` excludes everything but `go.mod` and `*.go`, so a
  key left in `relay/` never enters the build context either.
- Certificate, key and allow-list are mounted read-only at `/config` at run
  time. They must be readable by uid 65532; the README shows how.

### README (`relay/README.md`)

In order: what the relay is and what it sees (device ids and timing, not
message content: PV-27); make an ECDSA P-256 certificate and key with
`openssl`; build the image; first run with an empty
`/config/allow.txt` to read the pin and each refused device's id from the
log; add the ids and restart; set the address and pin in the app; check the
health status; the flags table; firewall (TCP 47400 inbound); limits. The
commands are written for Docker and noted to work with Podman as they are
(Podman needs `--format docker` at build time to keep `HEALTHCHECK`).

## Tests

Go unit tests in `relay/` (`main_test.go`, `server_test.go` or a new
`allow_test.go`):

- Allow-list parse: valid file with a name after an id and blank lines,
  uppercase id is lowercased, short id, non-hex id, empty file, missing
  file; each error names the line or the file.
- Server: an allowed device completes HELLO and is routed; a device not in
  the list is closed before HELLO and its full id is in the log; with no
  allow-list both connect (existing tests).
- Control on the refusal: the refused device must be one whose HELLO would
  otherwise succeed, so the test fails if the check is removed.
- `run`: each new flag reaches `Limits` (`-max-per-ip 1` refuses a second
  connection from loopback); zero, negative and non-number values exit 2;
  the `listening` log carries the right pin.
- Health: `/healthz` 200, other path 404, bad health address exits 2;
  `-probe` exits 0 against a live server and 1 against a closed port.

Manual runs on WSL2 Podman, recorded in `docs/verification/PV-29.md`:

- Follow `relay/README.md` step by step from a clean directory: build, run,
  read the pin and an id, allow-list, health status becomes `healthy`.
- `through_go_relay` style check is not repeated in the container; the app
  connecting to the containerised relay is a step for the owner on real
  devices, recorded as the owner reports it.
- No secret in the image: put a dummy `relay.key` in `relay/`, build, then
  `podman image save` and search the archive for `PRIVATE KEY` and for the
  file name: no match. Control: the same search finds the key in an image
  built from a test-only Dockerfile that copies the context into the final
  stage, which shows the search can find it.

## Calls made after the builder check

- "Limits" in acceptance criterion 3 means the real limitations, as the
  "Limits" sections of `PV-26.md` and `PV-28.md` do, plus the configured
  defaults. No load test. (My call.)
- Source IP in a container: rootful Docker with `-p` keeps the client's
  source IP, so `-max-per-ip` works. Rootless Podman with its default
  network (slirp4netns on 4.9) shows every client as one address, which
  turns `-max-per-ip` into a server-wide cap. The README runs Docker with
  `-p`, and for rootless Podman tells the operator to use
  `--network host`. The verification doc records which mode was run and
  what source IP the log showed. (My call.)
- Acceptance criterion 1 passes on the WSL2 Podman run of the README
  alone; the doc states it was WSL2, not a server. (The user decided.)

## Left to the builder

- Exact file split of the new Go code and test helpers.
- `openssl` command lines and the uid 65532 permission step in the README.
- Wording of log messages beyond the keys named above.
