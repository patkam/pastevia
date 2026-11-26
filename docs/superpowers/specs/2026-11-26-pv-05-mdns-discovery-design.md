# PV-05 — Device discovery over mDNS (design)

## Intent

FR-02: two Windows machines on one LAN find each other, or the user types an
IP when multicast is blocked. Discovery only: no pairing (PV-08), no transport
(PV-06). mDNS is never treated as identity (security page).

## Goals

- Announce the app over mDNS and browse for other instances.
- Manual fallback: the user enters `IP` or `IP:port`; it joins the list.
- A device that vanishes leaves the list within a bounded time.
- A minimal UI: real device list replacing the mock, plus an IP field.
- Unit tests for all portable logic; one `#[ignore]`d real-network test.
- `docs/verification/PV-05.md` with real results and limits.

## Non-goals

- No connection, handshake, pairing or data transfer. Nothing listens on the
  announced port yet.
- No reachability probe for manual entries (no protocol to speak).
- No device names; no settings; no macOS/Linux/mobile claim.

## Anti-goals

- The announcement must not reveal the computer name, user name or any
  clipboard content. The default mDNS host name (`<computer>.local.`) is
  replaced.
- A noisy or hostile LAN must not grow the list without bound or crash the app.

## Approaches

1. **`mdns-sd` crate — picked.** Pure Rust, own thread, no Bonjour install,
   MIT/Apache-2.0. Supports a custom host name and `verify()` for liveness.
2. `tauri-plugin-dns-sd` 0.1: young, wraps platform back ends; rejected.
3. Windows `DnsServiceRegister`/`DnsServiceBrowse` via `windows-sys`: more
   unsafe code, Windows only; rejected.

The user asked for the recommended option: core + IPC + minimal UI.

## Design

**Announcement.** Service type `_pastevia._tcp.local.`. Instance name and
host name are the device id (`<id>._pastevia._tcp.local.`, `<id>.local.`).
Port `47321` (reserved constant; PV-06 will listen on it). TXT holds only
`v=1`. Addresses come from `enable_addr_auto()`.

**Device id.** 32 lowercase hex chars from a random UUID v4, stored in
`<app_data_dir>/device-id`. A missing or malformed file is replaced with a
new id. It is random, so it reveals nothing about the machine.

**Portable core (`discovery.rs`, unit-tested).**

- `DeviceList`: map id → `Device { id, addr: SocketAddr, manual: bool }`.
  `found(id, addr)`, `lost(id)`, `add_manual(addr)`, `snapshot()` sorted.
  Ignores the own id. Caps at 64 devices; extra ones are dropped.
- `parse_manual(&str) -> Result<SocketAddr, DiscoveryError>`: IPv4 or IPv6,
  optional port (default `47321`), rejects unspecified, multicast and
  broadcast addresses, and port 0. Manual id = `manual-<addr>`.
- `is_device_id(&str)`: 32 lowercase hex. Instances failing it are ignored.
- `load_or_create_id(path)`: read, validate, else write a new id.
- `DiscoveryError` carries fixed labels only.

**mDNS adapter (`discovery/mdns.rs`, excluded from coverage like
`watcher/win32.rs`).** Registers the service, browses, and on a thread maps
`ServiceResolved` → `found` (first IPv4, else first IPv6, with its port) and
`ServiceRemoved` → `lost`. Every 30 s it calls `verify(fullname, 10 s)` for
each mDNS device; `mdns-sd` flushes records and sends `ServiceRemoved` when
no answer comes. Shutdown unregisters (goodbye packet) and stops the daemon.

**Timeout.** A clean exit sends a goodbye: the peer drops it at once. A crash
or cable pull is caught by the next verify: removal within about 40 s. Manual
entries never expire (documented limit until PV-06 gives a probe).

**IPC.** Two commands, both added to the capability allowlist:
`list_devices() -> Vec<DeviceView>` and `add_device(addr: String)`.
`DeviceView` has `id`, `addr` (string) and `manual`. Discovery starts in
Tauri `setup`; if it fails (no network), the app still runs and the list
holds only manual entries.

**UI.** The mock list becomes the real list, polled every 2 s via
`list_devices` (no event permission needed). Each row shows the first 8 chars
of the id (or "กรอกเอง") and the address. Below it: an `IP:พอร์ต` input and an
"เพิ่ม" button; errors map to Thai text like the clipboard errors.

## Left to the builder

- Exact `ResolvedService` field names in `mdns-sd` 0.22.
- Whether two daemons on one machine can see each other for the ignored test;
  if not, the test checks only the own announcement.
- Windows firewall behaviour on Private vs Public networks: measure and record.
