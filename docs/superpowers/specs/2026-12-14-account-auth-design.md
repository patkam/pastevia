# PV-35 — Accounts and auto sync between a user's devices (design)

Date: 2026-12-14. Size: a project (several deliveries, see "Delivery
order"). Requirement: FR-10 (sync across networks), NFR-01 (authenticated
encryption, no content outside the user's devices). Depends on PV-27
(end-to-end TLS through the relay), PV-28 (hybrid transport) and PV-29
(relay allow-list). Amends AGENTS.md ("no server or accounts") and ADR 0001.

## Intent

Today two devices sync only after the user pairs them, one pair at a time,
on the same LAN (PV-09 code or ADR 0002 QR), and a relay operator must copy
each device id into `allow.txt` by hand (PV-29). The owner wants Pastevia to
become a public service: anyone signs in, and the devices on their account
sync with each other, across networks, without pairing every pair and
without anyone editing a relay file.

The owner runs the account server and the relay for every user. So the
design must hold even against that operator, or anyone who takes over the
server or a user's Google account: they must not be able to read a user's
clipboard.

## Decisions taken with the owner

| Question                         | Decision                                                                                                                      |
| -------------------------------- | ----------------------------------------------------------------------------------------------------------------------------- |
| Who uses it                      | A public service; anyone can sign up.                                                                                         |
| Identity provider                | Google sign-in (OIDC) only. No passwords, no email sent by us. Sign in with Apple later, when the app ships on the App Store. |
| Manual pairing                   | Kept. Accounts are optional; LAN pairing without an account works as today.                                                   |
| How a new device becomes trusted | Approach A: an existing device of the account approves it by typing a code shown on the new device.                           |
| A revoked device rejoining       | Only after "Reset this device's identity": a new certificate, all its pins dropped. A tombstone is never lifted.              |
| Platforms for sign-in            | Windows first (deliveries 2–4). Android is a later delivery; iOS after that.                                                  |

## Goals

- `src-server/`: a new Go account server, separate from `relay/`. It signs
  users in with Google, keeps the list of devices per account, feeds the
  relay's allow-list and tells the app which relay to use. It never sees
  clipboard content and cannot make one device trust another.
- Sign in on a device in Settings. The first device of an account needs no
  approval.
- Add a device to an account: sign in on the new device, then approve it on
  any device already trusted in that account by typing the 6-digit code the
  new device shows. The approval runs the PV-09 pairing exchange over the
  relay, so the two devices need not share a LAN.
- After one approval the new device syncs with every device of the account:
  trust spreads device to device over pinned links, not through the server.
- Revoke a device from any trusted device of the account; the revocation
  spreads the same way and can never be undone by an old list.
- The relay reloads its allow-list when the server rewrites it, and closes
  sessions of devices no longer listed.
- AGENTS.md says what the server may and may not do.

## Non-goals

- Sign in with Apple, email and password, magic links, passkeys.
- A web client or a web account page (PV-30 is separate). Account deletion
  is done from the app.
- Push notifications. The app polls the server while it runs.
- Storing or forwarding clipboard content on the server (no store and
  forward, as PV-26).
- Sharing between different accounts (family groups).
- A signed membership log (approach C below). Kept as a later option.
- More than one relay or server instance; horizontal scaling.
- Account recovery that restores trust. A user who loses every device signs
  in again and starts with a new first device.

## Anti-goals

- Signing in alone makes a device trusted (approach B). A stolen Google
  account or a malicious server would then read clipboards.
- An approval that is a single "Allow" button. With one screen nothing is
  compared, and push fatigue wins (as in MFA push bombing).
- The server adding a device to a device's trust list, or undoing a
  revocation.
- Email addresses, IP addresses or clipboard data in the server's storage
  or logs.
- A device the user revoked coming back because an offline device still
  lists it.

## Constraints

- AGENTS.md: no comments in code or config; coverage of each component at
  or above 95 % (`src-server/` joins `src-app`, `src-core` and `relay`);
  mocks for system and network; IPC allow-list in Tauri; validate all
  external data; no new cryptography of our own.
- ADR 0001: device identity is the SHA-256 fingerprint of a self-signed
  ECDSA P-256 certificate; links are TLS 1.3 with pinned fingerprints.
  Accounts do not change this: the server registers fingerprints, it does
  not issue certificates.
- The owner has a free Apple ID: iOS builds are blocked in CI, so iOS
  sign-in ships after Windows and Android.
- Google requires, for a public OAuth client: a verified domain, a privacy
  policy URL and possibly a review. The owner does these, not the code.
- Thai personal data law (PDPA): keep the minimum, let users delete their
  account, publish a privacy notice.

## Approaches

How a new device becomes trusted (the owner picked A):

- **A. Approval on an existing device by typing a code.** Sign-in only lets
  a device ask; a trusted device of the account approves by typing the code
  the new device shows. The 6-digit code is the PV-09 commit-then-reveal
  code, run over the relay. Trust then spreads over pinned links with
  introducer tracking and tombstones. No new cryptography. Residual risks:
  a compromised trusted device can add devices (it already reads everything
  until revoked), and the server can remove devices from routing (a visible
  denial of service).
- B. Sign-in is trust. Simplest, but a stolen Google account or the server
  operator gets clipboard access. Rejected.
- C. A membership log signed by each device in turn (like a sigchain).
  Strongest against a compromised device adding others, but it is new
  cryptographic design (AGENTS.md) and a large project. Deferred.

Identity provider (the owner picked Google): own accounts with passwords
need password storage, email verification, resets and credential-stuffing
defences; email magic links still need mail sending and stored addresses.
Google needs neither.

## Security claim (checked)

A subagent was asked to break the first draft of approach A. Its findings
and how this design answers them:

| Finding                                                                                                       | Answer in this design                                                                                                                                                        |
| ------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A relay MITM on the pairing link gets one guess per approval: about 10^-6 per attempt. Holds.                 | Kept: PV-09 commit-then-reveal, single-shot per approval, every failure shown.                                                                                               |
| An "Allow" button on the old device lets an attacker win by naming a device "Your iPhone" (estimated 1–10 %). | The user must type the code shown on the new device. No one-tap approve, no approval started by the server, the server's device name is not proof.                           |
| Trust spreading lets one compromised device add devices everywhere, even after it is revoked.                 | Each device records who introduced each member; revoking a device also removes the devices it introduced. An add also needs the server to list the device under the account. |
| An offline device can resurrect a revoked device by sending an old list.                                      | Tombstones: a revoked fingerprint is kept forever and always wins over an add.                                                                                               |
| A server that carries revocations can hide them; a stolen Google account could revoke.                        | Revocation comes from a trusted device and spreads over pinned links. The server can only remove routing, which devices show as a notice.                                    |
| The approver might pin a different peer than the one the server listed.                                       | The approver pins the TLS peer of the pairing session and aborts unless it equals the fingerprint it chose from the list.                                                    |

Claim as stated in the design: a party that controls the server, the relay
and the user's Google account, but none of the user's trusted devices,
gets its device trusted with probability about 10^-6 per approval the user
starts, and every failed attempt shows on the approving device. This bound
covers the transport; the user-facing parts rely on the typed code and on
the rules above. A compromised trusted device is out of this bound: it can
read and add until it is revoked.

## Design

### Components

```text
 app (src-core, src-app) ──HTTPS + client cert──▶ src-server (Go, SQLite)
        │                                              │ writes allow file
        └──mTLS, E2E TLS inside──▶ relay (Go) ◀────────┘ (shared volume)
```

### Server: `src-server/`

- Go, standard library plus one dependency: a pure-Go SQLite driver
  (`modernc.org/sqlite`), so the image stays `scratch` and CGO stays off.
  Same layout, flags-only config and container pattern as `relay/` (PV-29).
- TLS: the server serves its own public certificate (files passed by flag,
  for example from Let's Encrypt; renewing them is the operator's job, as
  with the relay). The app checks it against the system's web roots; there
  is no pin. A mis-issued certificate gives an attacker only the server's
  own powers, which this design already treats as hostile.
- Two listeners, both terminated by the server itself (no TLS-terminating
  proxy in front, as the relay): the web listener on 443 serves only the two
  browser endpoints and never asks for a client certificate, so browsers
  show no certificate picker; the API listener (default 47402) requires the
  device certificate on every call, and the device is the SHA-256
  fingerprint of it, as on the relay. No bearer tokens are issued or stored.
  (Builder-check call: a proxy would strip the client certificate, and a
  shared listener could make Chrome on Windows prompt for one.)
- The source IP is used in memory for rate limits only; it is never stored
  or logged.
- Google client id and secret come from a file named by a flag, never from
  a flag value or the image.

API (JSON, strict decoding, size limits; `fp` is 64 lowercase hex):

| Method and path           | Caller      | Effect                                                                                   |
| ------------------------- | ----------- | ---------------------------------------------------------------------------------------- |
| `POST /v1/login`          | device      | Starts a login for this device. Returns `{id, url}`; expires after 5 minutes.            |
| `GET /v1/login/{id}/go`   | browser     | Redirects to Google with `state`, `nonce` and PKCE (S256).                               |
| `GET /v1/oidc/callback`   | browser     | Exchanges the code (client secret, PKCE), reads `sub`, binds the device to that account. |
| `GET /v1/login/{id}`      | same device | `pending`, `done` or `failed`. The app polls every 2 s until done.                       |
| `GET /v1/account`         | device      | `{devices: [{fp, name, created}], relay: {addr, pin}}` for the caller's account.         |
| `PUT /v1/devices/self`    | device      | Sets the caller's display name (1–64 characters).                                        |
| `DELETE /v1/devices/{fp}` | device      | Removes a device of the caller's account from the server (routing only).                 |
| `DELETE /v1/account`      | device      | Deletes the account and all its devices.                                                 |

- The ID token is taken from the token endpoint response over TLS, so its
  signature need not be checked (OIDC Core 3.1.3.7); `iss`, `aud`, `exp` and
  `nonce` are checked. Only `sub` is kept.
- Binding: a device belongs to at most one account. A device bound to an
  account cannot start a login; the app signs out first (see "Sign out"),
  so moving to another account always leaves the old one cleanly. A device
  can be bound only by the login it started, so a browser cannot bind
  someone else's device.
- Limits: at most 16 devices per account (HELLO lists up to 64 peers); login
  starts rate-limited per source IP; logins expire after 5 minutes and are
  then deleted.

Storage (SQLite):

```text
accounts(id, google_sub unique, created)
devices(fp primary key, account_id, name, created, last_seen)
logins(id, fp, state, nonce, pkce_verifier, expires, result)
```

No email, no IP address, no clipboard data. `last_seen` is the time of the
last API call, kept to the day.

Allow-list feed: after every change to `devices` the server writes every
`fp` of every account to the relay's allow file, one per line, by writing a
temporary file in the same directory and renaming it.

### Relay changes (`relay/`)

- `-allow` file is re-read when its modification time changes, checked
  every 5 s. A parse error keeps the previous list and logs it (start-up
  still fails closed, as PV-29).
- On reload, sessions whose device is no longer listed are closed.
- Nothing else changes: routing still needs both devices to list each other
  in HELLO.

### App: signing in

- Settings gets an "Account" section: Sign in with Google, the account's
  devices, Add device, Remove, Sign out, Delete account.
- Sign in: the core calls `POST /v1/login`, opens the URL in the system
  browser and polls `GET /v1/login/{id}`. No URL scheme or loopback listener.
- After sign-in the core reads `GET /v1/account`, sets the relay address and
  pin from it unless the user set a relay by hand, and polls it every 60 s
  while the app runs.
- If the account lists no other device, this device becomes the first
  member, trusted by no one yet and needing no approval.
- If the account lists a device that is already pinned on this device by
  LAN pairing, it does not become a member by itself (the server could list
  any LAN peer). The app asks "Add `<name>` to your account?" on this
  device; on yes this device approves it as in "adding a device" without a
  code, since LAN pairing already proved its identity, and records itself
  as its approver.

### App: adding a device (approval)

1. The new device, once signed in and not yet a member, shows: "Open
   Pastevia on a device already in your account, choose Add device, and
   type this code" and waits. Waiting arms a single-shot pairing responder
   reachable through the relay for 2 minutes (PV-09 rules C1–C3).
2. On a trusted device the user chooses Add device and picks the new device
   from the account's list. The list only says which fingerprint to dial.
3. The trusted device dials the new one in pairing mode over the relay
   (`dial_pairing` over a PV-28 relay stream), runs the PV-09 exchange, and
   aborts unless the TLS peer's fingerprint equals the one it picked.
4. The new device shows the 6-digit code. The user types it on the trusted
   device, which compares it in constant time. A mismatch, a timeout or
   cancel ends the session as a failed approval, shown on both.
5. On a match the trusted device pins the new one and sends `confirm`. The
   new device shows "Approved by `<name>`. Accept?" and pins on Accept
   (PV-09: each side removes the pin unless both accepted).
6. There is no notification that approves on one tap, and the server cannot
   start an approval.

The relay reads HELLO once per connection, so while an approval runs both
devices reconnect their relay session with the other's fingerprint added to
the HELLO list, and drop it again if the approval fails. The new device is
on the relay's allow-list from sign-in (at most 5 s later, see reload).

### App: membership spreading

Each device that is signed in keeps, besides its pins:

```text
pins(fp, origin)                              origin = "lan" (PV-09/QR pairing) or "account"
members(fp, name, approved_by, added)         approved_by = an fp, or "self" for the first device
tombstones(fp, revoked_by, at)                kept forever
```

- A new envelope type `members { approved: [{fp, name}], left: [fp],
  revoked: [fp] }` is sent over a pinned link when the link opens and after
  every change, only to members of the same account. `approved` lists only
  the devices the sender approved itself (builder-check call: entries are
  never forwarded, so `approved_by` is the same on every device and a
  cascade revoke removes the same devices everywhere). `revoked` lists every
  tombstone the sender holds: passing those on only removes trust, so any
  member can spread a revocation.
- On receipt a device first drops the whole envelope unless the sender is
  in its `members` and has no tombstone (a LAN-only peer or a stranger can
  neither add nor revoke). Then, in this order:
  - for each `revoked` fp it lacks a tombstone for: writes the tombstone,
    then runs the cascade below on its own `approved_by` records, removes
    the pins whatever their origin, and closes their links;
  - `left` is accepted only when it equals `[sender fp]`: removes the sender
    from `members` and removes its pin if its origin is `account` (a LAN
    pin stays); no tombstone;
  - for each `approved` entry: adds it only if it is not already a member,
    is not the sender, has no tombstone, and the server's current account
    list includes it; records the sender as `approved_by` (the first
    approver wins and is never rewritten), pins it with origin `account`
    and shows "X was added by Y".
- Catch-up: a device that was offline learns a new member from that
  member's approver when they next link. If the approver is gone, the user
  approves the device again from any member (typed code). Accepted cost.
- Cascade: revoking X also revokes every member whose `approved_by` is X,
  and so on transitively, so a chain of devices added from a compromised
  device goes with it. Each device computes the cascade from its own
  records on every new tombstone, so a revocation that races an approval
  still removes the newly approved device.
- Revoking a device X (from any member): write tombstones for X and its
  cascade (listed for the user to confirm),
  remove their pins whatever the origin, send `members{revoked}` to every
  member, and call `DELETE /v1/devices/{fp}` for each.
- If the server's account list drops a device (removed from another device,
  or by the operator), devices show a notice and stop routing to it through
  the relay, but keep the pin until a member revokes it. The server can
  disrupt, not grant.
- Sign out (leaving, not revoking): the device sends `members{left}` with
  its own fp, calls `DELETE /v1/devices/{fp}`, removes its pins of origin
  `account` and clears its account state. Its LAN pins and its tombstones
  stay, so a revoked device cannot come back through it later.
  It can rejoin later by approval, as any new device.
- Delete account: the device revokes every other member (as above, without
  the cascade prompt), signs out, then calls `DELETE /v1/account`. Members
  that were offline get the revocation when they next link with any member
  that received it; a device that never links again keeps stale pins, which
  the relay no longer routes once the account is gone.
- Reset identity: a revoked device (or any device, on request) can make a
  new certificate in the credential store. This drops all its pins, LAN
  ones included, and its account state; it then joins like a new device.
  A tombstone is never lifted (owner decision).
- A device that was paired on the LAN and is also a member keeps one pin
  with origin `lan`; joining the account does not change its origin.
- Accepted risks (second break attempt): a compromised member can revoke
  honest devices for good (denial of service; the user resets identity on
  them) and, until it is revoked, can approve devices; a device it approves
  hears only what it sends until that device links an honest member.

### AGENTS.md change

Replace "เริ่ม Windows รุ่นขั้นต่ำเฉพาะข้อความ ไม่มีเซิร์ฟเวอร์หรือบัญชี" with
rules to this effect (Thai, in the style of the file):

- Pastevia works without an account or server; account, server and relay
  are optional.
- The server must never receive clipboard content and must never be able to
  add trust between devices; it may only list devices and remove routing.
- The server keeps only the Google `sub`, device fingerprints, device names
  and dates; no email, IP address or content.

and add `src-server` to the coverage and verification commands.

## Delivery order

Each step is its own Notion sub-task under PV-35 and ends with its own
verification doc:

1. Server: login, account, devices, allow file; relay reload. Go only.
2. App sign-in and account list; relay set from the account.
3. Approval over the relay (pairing over a relay stream, typed code UI).
4. Membership spreading, revocation, tombstones, sign out, delete account,
   reset identity. Deliveries 2–4 are Windows only.
5. Android: sign-in, approval and membership on Android.
6. Owner steps: domain, Google OAuth client and verification, privacy
   notice, deploy server and relay together.

## Tests

- Server (Go): login flow against a fake Google (`httptest`) covering
  `state`, `nonce`, PKCE, `aud`, `exp` and replayed callbacks; a device
  cannot read or change another account; a login cannot bind another
  device; device cap; allow file written atomically and complete; strict
  JSON and size limits; nothing personal in logs (log checker as PV-26).
- Relay: reload adds and removes devices, closes removed sessions, keeps the
  old list on a bad file; control: the session survives if the close is
  removed.
- Core (Rust): mock server; approval succeeds only with the right typed
  code; wrong code, wrong peer fingerprint, timeout and cancel pin nothing;
  membership add needs server listing and no tombstone; tombstone beats a
  later add from an old list; cascade revoke is transitive and also runs on
  the receiver; a `members` envelope from a LAN-only peer is dropped; `left`
  naming another device is dropped; a second `approved` for a member does
  not change `approved_by`; a LAN pin listed by the server does not become
  a member without the local prompt; server removal does not unpin; sign
  out keeps tombstones; reset identity drops every pin.
- UI (TypeScript): Account section, waiting screen with code, code entry.

## Left to the builder

- HTTP client in `src-core` (reuse what the crate already has where
  possible) and the exact Tauri commands.
- SQLite schema details, migrations and file layout in `src-server/`.
- Exact UI copy and layout within the flows above (Thai and English, as
  `i18n.rs`).
