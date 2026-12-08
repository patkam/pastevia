# PV-24 History Search & Favorites — Design

Date: 2026-12-08. Ticket: PV-24 (FR-09). Builds on PV-23 (`387d874`).

## Intent

FR-09 asks that the received history can be searched, items marked as
favorites, and single items deleted. Acceptance criteria (Notion PV-24): Thai
search works; delete removes the right item; test results and real limits
recorded.

## Today

- `Inbox` (`sync.rs`) holds at most 50 items in memory. Each `Incoming.id` is an
  in-memory counter, unrelated to the SQLite row `id` in `history.rs`, so a
  single item cannot be deleted on disk.
- `History::prune` drops rows older than the chosen 1, 7 or 30 days, then keeps
  the newest 50.

## Approaches (favorites)

- A. Pinned forever: favorites never expire and are not pushed out by the cap.
  Breaks the AGENTS.md rule "limit count and age".
- B. Star only: favorites expire and are capped like every item. Least code, but
  a favorite has no effect beyond its mark.
- C. Not pushed out by the cap, still expire (picked by the owner): a favorite
  lives up to the chosen expiry even when more than 50 new items arrive. Keeps
  the age limit.

## Design

- Search, UI only: a search field filters the list shown by `IncomingList`. Both
  the query and each item's text and sender go through `normalize("NFKC")` and
  `toLowerCase()`, then `includes`. NFKC, not NFC: NFC leaves a decomposed
  SARA AM (`ํ` + `า`) apart from `ำ` (changed while planning). No new command; the list is at most 100
  items already in the UI.
- `history.rs`: a `fav INTEGER NOT NULL DEFAULT 0` column, added with
  `ALTER TABLE` when an older file lacks it. `push` returns the row id; `load`
  returns row id, sender, text and favorite flag. New `delete(row)` and
  `set_fav(row, on)`. `prune` drops rows past the expiry whatever their flag,
  then keeps the newest 50 rows with `fav = 0`.
- `FAV_CAP = 50`: marking a favorite when 50 are marked is refused with
  `favorite limit`. This keeps the count bounded (our call).
- `sync.rs`: `Incoming` gains `fav: bool` (sent to the UI) and the row id (not
  sent). Eviction in memory drops the oldest non-favorite. New
  `Inbox::remove(id)` and `Inbox::favorite(id, on)` change memory, and the row
  on disk when history is on and the item has one. An unknown id is an error.
- `lib.rs`: commands `remove_incoming(id)` and `favorite_incoming(id, on)`, each
  with its own permission in `capabilities/default.json` and the capability
  test.
- UI (`Incoming.tsx`, `i18n.ts`): per item a star button with `aria-pressed`
  and a delete button, each with an `aria-label` naming the sender; a search
  field labelled for screen readers; a "no match" line. Errors use the existing
  alert pattern.

## Behaviour kept

- With history off, favorites live in memory only and are lost on close, as
  every item is today.
- "Clear" removes favorites too.
- The in-memory list is not pruned by age while the app runs (PV-23).

## Non-goals

- A "favorites only" filter, sorting favorites to the top, search inside the
  database, fuzzy or Thai word-segmented search.
- Storing copied or sent text (AGENTS.md).

## Anti-goals

- Text or sender names in logs, errors or in clear on disk.
- An older `history.db` failing to open or losing rows.

## Verification

Unit tests: Thai query matches Thai text with and without NFC differences;
delete removes only the chosen row in memory and on disk, and survives restart;
favorites survive 50 newer items but not the expiry; the 51st favorite is
refused; an old file without `fav` opens and keeps its rows; the commands refuse
an unknown id; the UI filters, stars and deletes. All AGENTS.md gates, recorded
in `docs/verification/PV-24.md`. Android, iOS and installed builds are reported
as **not verified** unless run.
