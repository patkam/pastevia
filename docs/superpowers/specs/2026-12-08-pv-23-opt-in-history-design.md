# PV-23 Opt-in Clipboard History — Design

Date: 2026-12-08. Ticket: PV-23 (FR-09). Builds on the received history
(`2026-12-08-received-history-design.md`, commit `d40e1e5`).

## Intent

FR-09 asks for a clipboard history that is off by default, can be deleted and
has an expiry the user sets. Received history already stores received text
encrypted in SQLite with a fixed 7-day, 50-item limit and a clear button. It
is on by default and its age is fixed. PV-23 closes that gap.

Acceptance criteria (Notion PV-23): default off; expiry and delete work; no
content in logs; test results and real limits recorded.

## Owner decisions (this session)

1. Default off, following FR-09. The settings key stays `history_off`; only
   its default changes to `true`. A settings file that already holds
   `"history_off":false` (the owner's PC) keeps history on. A file without the
   key, or no file, means off. The key is not renamed, because
   `deny_unknown_fields` would reject an old file and reset every setting.
2. The user picks the expiry: 1, 7 or 30 days, default 7. The 50-item cap
   stays.

## Approaches

- Expiry as a choice of 1, 7 or 30 days (picked): one select, an allow-list
  check, no free-form input to validate.
- A number field from 1 to 30 days: more freedom, more validation and error
  text.
- Fixed 7 days: no code, but fails FR-09.

## Design

- `settings.rs`: `history_off` defaults to `true` (serde default and a manual
  `Default`); new `history_days: u8`, serde default 7. A loaded value outside
  `[1, 7, 30]` becomes 7; the other settings are kept.
- `history.rs`: `HISTORY_DAYS = [1, 7, 30]`. `History` keeps its maximum age
  (7 days when opened); `set_days(days)` changes it and prunes now. `prune`
  uses that age instead of the `HISTORY_MAX_AGE` constant.
- `sync.rs`: `Inbox::set_history_days(days)` passes it to the attached
  history. The in-memory list is not pruned; it lives until the app closes,
  as when history is turned off.
- `lib.rs`: at start the saved days are applied before `attach` loads rows.
  New commands `history_days` (returns the saved value) and
  `set_history_days(days)` (refuses a value outside the allow-list with
  `invalid history days`, saves the setting, then applies it), each with its
  own permission in `capabilities/default.json` and the capability test.
- UI (`Incoming.tsx`, `i18n.ts`): under the history switch, a select with
  "1 day", "7 days", "30 days", disabled while history is off. The switch
  label drops "for 7 days". Error falls back to `historyFailed`.

## Non-goals

- Deleting single items and search (PV-24).
- Storing copied or sent text (AGENTS.md).
- Pruning the in-memory list when the expiry is shortened.

## Anti-goals

- Text or sender names in logs, errors or in clear on disk. The existing test
  in `lib.rs` that rejects `print!`, `eprintln!` and `dbg!` in product code
  stays the guard for "no content in logs".
- A settings file from an older version being reset.

## Verification

Unit tests: default off with no file and with a file lacking the key; a file
with `history_off:false` stays on; `history_days` default and an out-of-list
value read as 7; rows older than 1 day are dropped after `set_days(1)` and kept
under 30; the command refuses 2; the UI select calls `set_history_days` and is
disabled while history is off. All AGENTS.md gates, recorded in
`docs/verification/PV-23.md`. Android, iOS and installed builds are reported as
**not verified** unless run.
