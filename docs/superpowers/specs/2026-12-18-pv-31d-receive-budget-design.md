# PV-31d Receive Budget and Handshake Caps Design

Status: approved by the owner on 2026-12-18.

ADR 0003 (`docs/adr/0003-rich-text-and-files.md`, section Files and the
PV-31d follow-up ticket) is the authority for every limit and for the
acceptance criteria. This document records only how it is built and the
points the ADR left open.

## Why

The image path accepts any number of incoming links and has no memory
budget. PV-31a and PV-31b must not ship before this is closed.

## Goals

- One budget for all held and in-progress transfers, with a share per peer.
- Caps on links and on handshakes that are still pending, for LAN and relay.
- Deadlines that a peer cannot extend by staying busy or by not reading.

## Non-goals

- Rich text, files, throughput (PV-31a, PV-31b, PV-31c).
- The browser client: it has no receiver for chunk transfers.
- Any wire format change or new dependency.

## Approaches

1. **One `Budget` owned by `Sink`, with guards that return their charge on
   drop (chosen).** LAN and relay already share `Sink`, so both count in one
   place, and no exit path can forget to return a charge.
2. A `tokio::sync::Semaphore` per limit. It fits a total, but a share per
   peer needs a map of semaphores and cannot answer "would eviction help?".
3. Separate budgets for LAN and relay. Rejected: a peer on both paths would
   be counted twice, which the ADR forbids.

## Parts

- **`Budget`** (`src-core/src/budget.rs`): 75 MiB in total, 25 MiB per peer,
  2 links per peer, 8 links in total, keyed by the fingerprint of the inner
  TLS session. `charge` and `link` return guards.
- **`Images`**: each item holds its charge. The cap of 5 images becomes a cap
  per peer, and eviction only ever removes the same peer's oldest image.
- **Receiver loop**: charges the declared size at chunk 0, reserves the
  buffer once with `try_reserve_exact`, and bounds every wait, including
  sends, by the time left of `TRANSFER_LIMIT`.
- **`Gate`** (`src-core/src/transport/gate.rs`): 8 pending handshakes, 2 per
  key. A third from one key is closed; a full gate evicts a random entry. The
  LAN listener, the relay acceptor and the pairing port each own one gate.
  The LAN key is the full canonical IP address; the relay key is the claimed
  `from`.
- **Deadlines**: LAN 2 s from TCP accept for TLS and the WebSocket upgrade;
  pairing port 2 s for TLS only; relay 10 s on both ends, because a dialer
  that gives up at 5 s makes the acceptor's 10 s useless.

## Decisions on points the ADR left open

- **A peer at its share sends a new image.** Its own oldest images are
  evicted to make room, but only when that is enough; otherwise nothing is
  evicted and the transfer is refused with `too_large`. Refusing at once
  would block a third 10 MiB image until the user presses Clear. Cost: if
  the new transfer then fails, the evicted images are already gone.
- **Sender message.** A remote `too_large` for an image now reads "device has
  no room for the image". The sender already checks 10 MiB locally, so the
  old text would be wrong.

## Accepted limits

- Three peers that fill their shares block a fourth until the user drops
  images.
- After a sudden network loss a dead link keeps its slot for up to 20 s
  (heartbeat plus reply timeout). With two such links the peer cannot
  reconnect during that time.
- A relay attempt to a peer that never answers now takes up to 10 s, not 5 s.
- The LAN pre-authentication denial of service accepted in ADR 0003 remains.
