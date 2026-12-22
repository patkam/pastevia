# PV-31c verification — Chunk Throughput

Date: 2026-12-22. Branch `pv-31c-chunk-throughput`, base `df2cc29`. Platform:
Windows 11, one PC, loopback only.

## Acceptance criterion

| Criterion (ADR 0003, PV-31c)                                        | Result                                     |
| ------------------------------------------------------------------- | ------------------------------------------ |
| The cause of about 13 ms per chunk is identified, with measurements | Met: a timer wait in the sender, see below |

## Cause on a LAN

After every chunk the sender checked for an early refusal with
`timeout(Duration::ZERO, link.recv())`. When no reply is waiting, that call
does not return at once: it waits for the next timer tick. Tokio rounds the
deadline up to a millisecond, and Windows wakes the thread later still.

Temporary timing code, release build, 26,214,400 bytes in 534 chunks, three
interleaved rounds:

| Check after each chunk | Whole transfer | Spent in the check                |
| ---------------------- | -------------- | --------------------------------- |
| Zero timeout (before)  | 5.23–5.81 s    | 4.65–5.18 s, 8.7–9.7 ms per chunk |
| Poll once              | 0.27–0.53 s    | 6–8 ms in total                   |
| Yield, then poll once  | 0.33–0.39 s    | 8–14 ms in total                  |
| No check               | 0.34–0.54 s    | under 1 ms in total               |

The same zero timeout alone, with no network, took 6.0 ms each. PV-31 measured
13 ms per chunk on 2026-12-18; the size of the wait varies with the system
timer. Encoding all chunks took 27–78 ms and sending them 0.2–0.6 s.

## Cause through the relay

The relay's own rate limit: 2 MiB/s after a 4 MiB burst (`relay/limits.go`).
534 frames of about 65.8 KB are 35.1 MB on the wire, which needs about 14.7 s.
Measured: 14.9 s with every variant that completed.

The relay path has no flow control. The relay keeps at most 32 frames or 1 MiB
for a receiver and answers `busy` beyond that. The slow timer had been spacing
the frames by accident. Without it, 4 of 7 sends failed; the failure that was
instrumented was `busy`. With 1, 3, 5 or 8 ms between chunks, 8 of 8 sends
passed.

## Change

- The sender yields once and polls once, with no timer.
- Through the relay it pauses 5 ms after each chunk (`RELAY_PAUSE`). This costs
  up to about 0.4 s for a transfer inside the 4 MiB burst and nothing beyond
  it, because the rate limit is slower.
- The protocol and the 25 MiB file limit are unchanged.

| 26,214,400 bytes, final code       | Time                     |
| ---------------------------------- | ------------------------ |
| Loopback, three runs               | 0.30, 0.36 and 0.52 s    |
| Local Go relay, four runs in a row | 14.9 s each, none failed |

These timings used a release build without link-time optimization.

## Tests

| Test                                                 | Shows                                                               |
| ---------------------------------------------------- | ------------------------------------------------------------------- |
| `lan_chunks_never_wait_for_a_timer`                  | No virtual time passes on a LAN send. Failed first: 3 ms            |
| `relay_chunks_are_spaced`                            | At least 5 ms per chunk with the relay settings. Failed first       |
| `rejected_transfer_stops_early`                      | A refusal still stops the transfer. With the check removed it fails |
| `largest_file_through_go_relay` (ignored by default) | The relay sender really uses the pause                              |

## Gates

Run on 2026-12-22 on the final code.

| Gate                                                             | Result                                     |
| ---------------------------------------------------------------- | ------------------------------------------ |
| `pnpm lint`, `pnpm build`                                        | exit 0                                     |
| `pnpm test`                                                      | 230 passed, lines 99.52%                   |
| `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` | exit 0                                     |
| `cargo test`                                                     | 752 passed, 0 failed, 20 ignored           |
| `cargo audit`                                                    | exit 0, 9 allowed warnings                 |
| `cargo cov`                                                      | lines 95.84%, on the second run, see below |
| `through_go_relay` (real Go relay on this PC)                    | 1 passed                                   |
| wasm32 build, clippy and browser test                            | exit 0, 2 passed                           |
| `gofmt -l .`, `go vet ./...`, `go test -coverprofile`            | exit 0, total 96.5%                        |

The first `cargo cov` failed on `cancel_while_waiting`, in a file this branch
does not touch. It expects a port to be free 50 ms after a cancel. It also
failed in one PV-31b run and one earlier run here, and passed when run again.

The change was reviewed by its author only; no fresh reviewer read it.

## Not tested

- Real networks and two PCs; every number here is loopback.
- A receiver whose download is slower than 2 MiB/s. From the code, the relay's
  queue would still fill and the send would fail with `busy`. This was already
  so before the change; fixing it needs flow control in the protocol.
- macOS, Linux, Android and iOS: not compiled or run.
