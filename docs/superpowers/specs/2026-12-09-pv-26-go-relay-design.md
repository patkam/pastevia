# PV-26 — Go relay prototype (design)

Date: 2026-12-09. Size: a project. Requirement: FR-10 (send encrypted data
across networks). Depends on PV-10 (device identity, mutual TLS) and PV-15.

## Intent

Two paired devices on different networks cannot reach each other over the
LAN. A relay on the internet lets each device keep one outgoing connection
and forwards opaque bytes between them. Notion PV-26 asks for an
authenticated connection, routing, limits and no payload logging, with
three acceptance criteria:

1. Ciphertext passes between two peers.
2. An unauthorized peer is rejected.
3. Real test results and limits are recorded.

## Goals

- A Go server under `relay/` that accepts TLS 1.3 connections with a
  device certificate, identifies each device by the SHA-256 of its
  certificate (the same value as `Fingerprint::of` in
  `src-core/src/transport/tls.rs`), and forwards frames between two devices
  only when each lists the other.
- Hard limits on frame size, list size, connection count, time and rate.
- Logs that never contain payload bytes, checked by a test.
- `docs/verification/PV-26.md` with the acceptance table, gates and limits.

## Non-goals

- No Rust client and no app change (PV-28 wires the relay into the app).
- No end-to-end envelope (PV-27). The relay forwards whatever bytes it gets;
  the tests send random bytes standing in for ciphertext.
- No container, config file, healthcheck or deploy docs (PV-29).
- No store-and-forward: a frame for an offline device is refused, not
  queued.
- No accounts, database, metrics endpoint or multi-instance routing.

## Anti-goals

- The relay writes payload bytes anywhere (log, disk, error text).
- The relay tells a sender that is not allowed whether the target is online.
- The relay holds any key that can decrypt payloads.

## Constraints

- AGENTS.md: no comments in code or config (Go doc comments included),
  tests explain intent, coverage at least 95 %.
- Go standard library only; no new dependency (Go 1.27.4 is installed).
- Windows is the only platform run. Nothing is claimed for Linux, where the
  relay would really be deployed.
- The tests run on loopback in one process; no run across two real networks
  is claimed.

## Approaches

Authorization (picked by the user: A):

- A: mutual TLS with the device certificate, plus a mutual allow-list. Each
  device sends the fingerprints of its paired devices after connecting; the
  relay forwards A to B only if each lists the other. Reuses the identity
  the app already has; the relay keeps no secret. The relay sees who talks
  to whom.
- B: a shared room token from pairing. Simpler, but the token is a bearer
  secret the relay sees; a leaked token lets anyone join.
- C: an open relay that relies on PV-27 alone. Fails the "unauthorized
  reject" criterion.

Transport (picked by the user: 1):

- 1: raw TLS 1.3 with length-prefixed frames. Go standard library only;
  PV-28 needs only `tokio-rustls`, which the app already uses. Does not pass
  an HTTP proxy.
- 2: WebSocket over TLS. Passes HTTP proxies and reuses
  `tokio-tungstenite`, but adds a Go dependency and an HTTP handshake to
  bound.

## Design

### Connection

- TLS 1.3 only. ALPN `pastevia-relay/1`; a client without it is refused.
- The server certificate and key are PEM files given by flags `-cert` and
  `-key`; `-addr` sets the listen address (default `:47400`). Clients pin
  the server certificate's SHA-256 (the tests do; PV-28 decides how the app
  learns it).
- Client certificate required (`RequireAnyClientCert`): exactly one
  certificate, ECDSA P-256 public key, matching what `Identity::generate`
  makes. The TLS handshake proves the client holds the key. Validity dates
  are not checked: the certificates are self-signed and trust comes from
  the fingerprint, as on the LAN.
- Device id = SHA-256 of the client certificate DER, 32 bytes.

### Frames

Every frame is a 4-byte big-endian length (1 to 512 KiB) followed by that
many bytes. The first byte is the kind.

| Kind | Name    | Direction      | Body after the kind byte                |
| ---- | ------- | -------------- | --------------------------------------- |
| 0x01 | HELLO   | client → relay | 1 to 64 peer ids, 32 bytes each         |
| 0x02 | SEND    | client → relay | target id (32) + payload (at least 1 B) |
| 0x03 | DELIVER | relay → client | sender id (32) + payload                |
| 0x04 | PING    | client → relay | empty                                   |
| 0x05 | PONG    | relay → client | empty                                   |
| 0x06 | NACK    | relay → client | target id (32) + reason (1 byte)        |

- HELLO must be the first frame and must arrive within the handshake
  deadline. It fixes the allow-list for the life of the connection; a
  device that pairs or revokes reconnects with a new list.
- NACK reasons: `1` undeliverable (target offline **or** not mutually
  allowed; one code on purpose, so a sender that is not allowed learns
  nothing about the target), `2` busy (target's send queue is full). NACK 2
  means "send again later": PV-28 retries it; NACK 1 is final.
- Anything else closes the connection with no reply: an unknown kind, a
  bad length, a second HELLO, SEND or PING before HELLO, an empty payload,
  or a frame over the size limit.
- A sender faster than the rate limit is not closed: the relay reads its
  next frame only when the byte bucket allows, and TCP slows the sender.
- 512 KiB is above the app's `MAX_FRAME` (about 388 KiB) with room for the
  PV-27 envelope.

### Routing

- A registry maps device id to its live session. A new session for an id
  already connected replaces the old one, which is closed: only the holder
  of that certificate key can open it.
- SEND from A to B is delivered as DELIVER (sender A) only when B is
  connected, B's list holds A, and A's list holds B. Otherwise NACK 1.
- Each session has a bounded outgoing queue (32 frames) drained by one
  writer. A full queue gives the sender NACK 2; the relay never blocks a
  sender on a slow receiver.

### Limits

| Limit                      | Value                                                                                            |
| -------------------------- | ------------------------------------------------------------------------------------------------ |
| Frame size                 | 512 KiB                                                                                          |
| Peers in HELLO             | 64                                                                                               |
| Concurrent connections     | 1024; the next one is closed at once                                                             |
| Connections per source IP  | 16, counting handshakes in progress; the next one is closed at once                              |
| TLS handshake + HELLO      | 10 s                                                                                             |
| Idle (no frame read)       | 90 s; the client sends PING                                                                      |
| One write                  | 10 s; a stuck receiver is closed                                                                 |
| Outgoing queue per session | 32 frames and 1 MiB                                                                              |
| Rate per connection        | byte bucket: 4 MiB burst, 2 MiB/s refill; each frame costs at least 1 KiB; reads wait for tokens |

The values are constants in code. PV-29 makes them configurable if needed.
At 2 MiB/s a 10 MiB image takes about 5 s after the burst; recorded as a
limit.

### What "unauthorized" means here

A device with no certificate, a certificate of the wrong type, or the
wrong ALPN is refused at the handshake. A device with any valid P-256
certificate can connect, but it can reach only a device that lists it and
that it lists; every other SEND gets NACK 1. The acceptance criterion is
read this way.

### Accepted risks (prototype)

- Anyone can make a certificate and connect, so two devices of one person
  who list each other can use the relay as a free pipe, up to the rate
  limit. A real fix needs relay registration or an operator token (PV-29).
- The per-IP cap slows a flood from one address, not one from many
  addresses, and it can cap many users behind one NAT.
- The relay sees which device ids talk to each other and when.
- Queued frames can hold up to 1 MiB per session, so about 1 GiB with 1024
  connections whose receivers read slowly.
- Frames still queued when a session closes are dropped without a NACK
  (no store-and-forward).

### Logging

- `log/slog` JSON to stderr. Messages from a fixed set: `listening`,
  `connected`, `hello`, `closed`, `rejected`.
- Fields only from an allow-list: `time`, `level`, `msg`, `addr`, `peer`
  (first 8 hex characters of the device id), `peers` (list count),
  `reason` (a fixed word such as `bad-frame`, `timeout`, `replaced`,
  `capacity`, `ip-limit`, `tls`).
- `addr` is the listen address only. Never payload bytes, payload length,
  target ids or client IP addresses.

### Layout

- `relay/go.mod` (module `github.com/patkam/pastevia/relay`).
- `relay/main.go`: `main` only calls `run(args, stderr)`, which parses
  flags, loads the key pair and serves; `run` is what the tests cover.
- `relay/frame.go`, `relay/server.go` and their `_test.go` files.
- `relay/cover.out` is added to `.gitignore`.

## Tests (the acceptance evidence)

- Two test clients with fresh P-256 certificates, each listing the other,
  exchange random bytes both ways; the bytes arrive unchanged with the right
  sender id.
- Unauthorized cases each get the documented result: no client certificate
  (handshake fails), an RSA certificate, wrong ALPN, no HELLO before the
  deadline, SEND before HELLO, a one-sided list (NACK 1), a target that is
  offline (NACK 1, same bytes as the one-sided case), revoke by reconnecting
  with a list that drops the peer.
- Every frame rule and limit above has a test: size, list size, unknown
  kind, second HELLO, empty payload, idle, connection cap, per-IP cap, full
  queue, replaced session. The rate test checks that a sender past the
  burst is slowed (elapsed time matches the refill) and stays connected.
  Time-based limits are tested with the values passed in small, so the
  suite stays fast.
- Log check: run the whole exchange with a marker payload, parse every log
  line as JSON, and require exact keys from the allow-list and messages
  from the fixed set; the marker must not appear. A control feeds the
  checker a line with one extra key and one with a payload field and
  requires both to fail, so the check is shown to bite.

## Gates

Added to AGENTS.md and to `.githooks/pre-commit` (builder's call), run in
`relay/`:

```text
gofmt -l .                      must print nothing
go vet ./...
go test ./...
go test -coverprofile=cover.out ./...
go tool cover -func=cover.out   total at least 95 %
```

`go test -race` needs cgo; it is run if a C compiler is present and
reported **not verified** otherwise.

## Builder's calls

- Gate commands added to AGENTS.md and the pre-commit hook, so every
  commit needs Go installed.
- Port 47400 as the default, next to the app's LAN ports.
- One NACK code for offline and not allowed.
- Limit values in the table above.
- TLS session tickets off, as in the app's rustls config.
- A HELLO holding duplicate ids or the device's own id is accepted; the
  duplicates change nothing and the own id never matches a send.
- The mutual allow-list check runs before the queue check, so a sender
  that is not allowed never sees NACK 2.

## Decided after the builder check

- The per-IP cap (16 connections, handshakes included) is added; the free
  pipe and NAT effects are accepted risks for the prototype.
- Rate limiting slows reads instead of closing; NACK 2 means "send again
  later".
- After the final review: the outgoing queue is also capped at 1 MiB per
  session (16 MiB per session, 16 GiB in total was possible), and a sender
  whose own queue cannot take its NACK or PONG is closed with reason `busy`
  instead of losing that reply.
