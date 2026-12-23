---

title: Data on your device
summary: What Pastevia stores, how it is encrypted and how to erase it
---

## What is stored {#stored}

By default, no text is written to disk. Received text is gone when you close the app.

If you turn on **Keep received text** in Settings, the app stores received text only: up to 50 items, for 1, 7 or 30 days. Favorites are counted separately. Text you copy yourself or send is never stored.

The app also stores the device name, the list of paired devices and your settings.

## How it is encrypted {#encryption}

Each text and its sender's name are encrypted with AES-256-GCM. The time it arrived and whether it is a favorite are not encrypted.

The device's key is kept in the system's key store:

| System      | Key store                              |
| ----------- | -------------------------------------- |
| Windows     | Credential Manager                     |
| macOS, iOS  | Keychain                               |
| Linux       | Secret Service                         |
| Android     | A file encrypted with Android Keystore |
| Web browser | IndexedDB in the browser profile       |

The browser's key is not in a system key store, so it is less protected than in an installed app.

## When it expires {#expiry}

Expired text is deleted within 1 hour while the app is open. If the app is closed, the text stays, encrypted, until you open the app again.

## Erase it {#erase}

1. Press **Clear** on the received list
2. Delete favorites one by one
3. Turn off **Keep received text** in Settings. Everything stored is deleted
4. Unpair every device

Do all four before you uninstall, because the uninstaller may leave the app's data on the computer.
