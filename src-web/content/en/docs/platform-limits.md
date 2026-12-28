---

title: Platform limits
summary: What Windows, macOS, Linux, Android, iOS and the web can and cannot do
---

This page follows the [test results in the repository](repo:docs/verification/PV-32.md) and the [{{version}} release notes](repo:docs/releases/{{version}}.md).

## Windows 11 {#windows}

- Supported, with an installer
- Pairing, sending text and Auto Sync are tested with a real Mac over Wi-Fi. See the [results](repo:docs/verification/PV-18.md)
- Files and formatted text go only between Windows PCs, and have not been tried on real computers
- Accepts connections only on networks set to Private

## macOS {#macos}

- Experimental. Tested on one real Mac, a 2015 MacBook Pro (Intel, macOS 14), which paired and synced with a Windows PC. See the [results](repo:docs/verification/PV-16.md)
- Not tried on a real Mac with an Apple chip, only in automated tests

## Linux: X11 and Wayland {#linux}

- Experimental. The installed app has paired and synced only in automated tests, on X11
- On Wayland, Auto Sync needs a desktop with data-control (`ext_data_control_manager_v1` or `zwlr_data_control_manager_v1`). Without it, the app says the desktop does not support Auto Sync
- Not tested on a real GNOME or KDE desktop

## Android {#android}

- Experimental. Tested on an emulator only, never on a real phone
- Can read the clipboard only while the app is open. Background sync is not promised
- Auto Sync sends the latest clipboard text when you turn it on or return to the app. Text copied while Pastevia is open is not sent yet, so press Send
- You can share text from another app to Pastevia, then choose a device and press Send

## iOS {#ios}

- Experimental. Sharing from other apps is tested on a simulated iPhone, but this version has never been opened on a real one
- You paste and send by hand. Auto Sync can only receive
- Does not search the LAN, so you [type the IP address](/docs/pairing/#manual-ip)
- If iOS does not allow the paste, paste into the text field yourself

## Web browser {#web}

- Tested on Chrome
- Text only, without Auto Sync
- Needs a relay that serves the web page. See [run your own relay](/docs/self-host-relay/)
