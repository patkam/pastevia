---

title: Privacy and security
summary: What Pastevia stores, how it encrypts, which risks remain and how to report a vulnerability
updated: 2026-12-25
---

## Data on your device {#stored}

- By default, no text is written to disk
- If you turn storage on, the app keeps received text only, encrypted, up to 50 items (favorites not counted) for 1, 7 or 30 days, and you can clear it
- Text you copy yourself or send is not stored
- The app does not write clipboard content to system logs

Sources: [history.rs](repo:src-core/src/history.rs), [PV-23](repo:docs/verification/PV-23.md), [ADR 0001](repo:docs/adr/0001-lan-tls-pairing.md)

## Pairing {#pairing}

- Both devices have to confirm the same 6-digit code before they are saved as trusted
- Someone intercepting the connection has about a 1 in a million chance of guessing the code per pairing, and a wrong guess shows up as a failed pairing
- Devices that are not paired cannot connect, and you can unpair at any time

Sources: [ADR 0001](repo:docs/adr/0001-lan-tls-pairing.md), [PV-09](repo:docs/verification/PV-09.md)

## Sending {#transport}

- Every connection uses TLS 1.3, and both sides check each other's certificate
- Through a relay, the devices encrypt directly to each other. The relay sees device ids, times, data sizes and which devices talk, but cannot read the content
- On a relay set up as in the guide, only device ids on its allow list can connect

Sources: [ADR 0001, PV-27 section](repo:docs/adr/0001-lan-tls-pairing.md), [PV-27](repo:docs/verification/PV-27.md), [relay guide](repo:relay/README.md)

## Updates {#updates}

- The desktop app asks GitHub for a new version when it opens and every 24 hours, so GitHub sees your IP address. The app never sends your text or paired devices, and you can turn the check off
- The Android app asks GitHub in the same way when it opens, and at most once a day while it stays open. You can turn that off too. It only tells you and opens the download page. It does not install anything
- The desktop app installs only files signed with Pastevia's key, and only when you press the button

Sources: [updates from inside the app](repo:docs/desktop-updates.md), [updates.rs](repo:src-core/src/updates.rs)

## Risks that remain {#risks}

- Whoever controls a relay that serves the web client can change the page to read the browser's texts and keys
- The Windows installer is not code-signed yet
- Auto Sync skips only content the source app marks as secret. A password from an app that does not mark it is sent too
- Other machines on your LAN can tell that you use Pastevia, because the app announces a device id and IP address so that it can be found
- Expired text stays on the device, encrypted, while the app is not opened
- It has been tested on only one pair of real computers, a Windows PC and a Mac, and no outside auditor has reviewed the code

Sources: [{{version}} release notes](repo:docs/releases/{{version}}.md), [ADR 0001, PV-30 section](repo:docs/adr/0001-lan-tls-pairing.md), [PV-32](repo:docs/verification/PV-32.md)

## This website {#website}

This website has no cookies, analytics or trackers, and loads nothing from other domains. The search box works inside your browser. The host is Vercel, which sees your IP address when you open a page, as any host does.

Source: [website code](repo:src-web/README.md)

## Report a vulnerability {#report}

Don't open a public issue. [Report it privately on GitHub](https://github.com/patkam/pastevia/security/advisories/new) with steps to reproduce, the impact and the version.

Source: [SECURITY.md](repo:SECURITY.md)
