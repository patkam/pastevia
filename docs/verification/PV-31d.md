# PV-31d verification — Receive Budget and Handshake Caps

Date: 2026-12-18. Branch `pv-31d-receive-budget`, base `0d9ab1f`. Platform:
Windows 11 only (the owner's PC).

Spec: `docs/superpowers/specs/2026-12-18-pv-31d-receive-budget-design.md`.
Plan: `docs/superpowers/plans/2026-12-18-pv-31d-receive-budget.md`.
Decision: `docs/adr/0003-rich-text-and-files.md`.

## Acceptance criteria

| Criterion (ADR 0003, PV-31d)                                     | Test                                                                                                                                                                                              |
| ---------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Parallel 10 MiB images from one peer stay within its share       | `peer_share_caps_parallel_transfers`, `refused_reservation_rejects_before_storing`, `buffer_is_reserved_once_at_declared_size`; through the real receiver: `received_images_use_the_sinks_budget` |
| Received images stay charged until dropped                       | `clear_and_remove_return_charges`, `duplicate_image_returns_its_charge`                                                                                                                           |
| One peer's images never evict another peer's                     | `one_peers_images_never_evict_anothers`, `reserve_evicts_own_oldest_when_share_is_full`, `reserve_keeps_own_images_when_eviction_cannot_help`                                                     |
| A peer on LAN and relay at once is counted once                  | `lan_and_relay_links_count_as_one_peer`                                                                                                                                                           |
| A third link from one peer is refused                            | `third_link_is_refused_and_a_closed_one_frees_its_slot`                                                                                                                                           |
| A ninth link in total is refused                                 | `ninth_link_in_total_is_refused`                                                                                                                                                                  |
| A third pending handshake from one LAN address is closed         | `third_pending_connection_from_one_address_is_closed`                                                                                                                                             |
| `::ffff:a.b.c.d` equals `a.b.c.d`; hosts in one /64 are separate | `source_is_the_full_canonical_address` (the key only, no real IPv6 hosts)                                                                                                                         |
| A LAN handshake not finished 2 s after TCP accept is closed      | `stalled_handshakes_are_closed_at_the_deadline` (silent, and half a ClientHello; limit set to 200 ms), `default_deadlines_match_the_adr`                                                          |
| A slow relay handshake completes within its 10 s                 | `slow_relay_handshake_completes` (simulated delay: 300 ms round trip plus queueing), `stalled_relay_handshake_ends_at_ten_seconds`                                                                |
| A pairing confirmation that waits 30 s still succeeds            | `slow_confirmation_outlives_the_tls_deadline` (scaled: 400 ms wait against a 100 ms limit), `default_deadlines_match_the_adr`                                                                     |
| A full quota evicts a random pending handshake                   | `full_gate_evicts_one_and_admits_the_new`, `eviction_is_not_always_the_oldest`                                                                                                                    |
| A third pending relay handshake for one `from` is closed         | `third_pending_relay_handshake_for_one_sender_is_closed`                                                                                                                                          |
| A stalled transfer returns its charge at `TRANSFER_LIMIT`        | `peer_that_never_reads_is_dropped_by_the_deadline`, `busy_peer_cannot_outlast_the_deadline`, `failed_transfer_returns_its_charge`                                                                 |

Each new behavior test was run and seen failing before its implementation,
by assertion or, for new types, as a compile error. The exception is
`received_images_use_the_sinks_budget`, added after the code: it was seen
failing when the receiver was changed to use an empty budget on every call.

## Found in review and fixed

| Finding                                                                                                                                                                                          | Fix                                                                                                 | Test (failed first)                                                                         |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------- |
| Every finished relay send kept one of the peer's two slots for about 20 s, so the third send failed                                                                                              | The sender closes the WebSocket after each relay send, in the app and in the browser client         | `finished_relay_sends_free_their_slots`, `finished_sends_free_their_slots` (browser client) |
| Resending an image that had already arrived could evict images, even itself                                                                                                                      | A known transfer id is read to the end, acknowledged and discarded, without a charge or an eviction | `resent_image_is_acknowledged_without_evicting`                                             |
| `through_go_relay` failed once with `device offline` on its first send. The client marks its session up before the Go relay registers it. Run six at a time, base and branch each failed 1 of 60 | The test repeats the first send until the relay knows the other device                              | `through_go_relay`                                                                          |

## Gates

Run on 2026-12-18 on the final code.

| Gate                                                              | Result                                         |
| ----------------------------------------------------------------- | ---------------------------------------------- |
| `pnpm lint`                                                       | exit 0 (1 older style hint)                    |
| `pnpm test`                                                       | 207 passed, lines 99.65%                       |
| `pnpm build`                                                      | exit 0                                         |
| `cargo fmt --check`                                               | exit 0                                         |
| `cargo clippy --all-targets -- -D warnings`                       | exit 0                                         |
| `cargo test`                                                      | 627 passed, 0 failed, 14 ignored               |
| `cargo cov`                                                       | lines 96.48%                                   |
| `cargo test --lib through_go_relay -- --ignored`                  | 1 passed, against the real Go relay on this PC |
| `cargo build` for `pastevia-proto` on wasm32                      | exit 0                                         |
| `cargo clippy` for `pastevia-proto` and `pastevia-wasm` on wasm32 | exit 0                                         |
| wasm browser test with ChromeDriver                               | 2 passed                                       |
| `gofmt -l .` and `go vet ./...`                                   | no output, exit 0                              |
| `go test -coverprofile`                                           | total 96.5%                                    |

## Not tested

- Two real machines, and a relay over the internet: every network result is
  loopback or an in-memory stream on one PC.
- Real memory use under attack: the tests check charges and buffer capacity,
  not the process's memory.
- macOS, Linux, Android and iOS.

## Accepted limits

- Three peers that fill their shares block a fourth until images are dropped.
- A dead link keeps its slot for up to 20 s.
- A relay send that is cancelled, or comes from an older version, does not
  close its link, so it also keeps a slot for up to 20 s.
- The browser client still gives a relay handshake 5 s, not 10 s.
- A relay attempt to a peer that never answers takes up to 10 s, not 5 s.
- A host on the LAN can still deny pairing and sync before authentication, as
  accepted in ADR 0003.
