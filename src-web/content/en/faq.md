---

title: Questions and answers
summary: Short answers about using Pastevia and fixing common problems
---

# General

## Is it free? {#free}

Yes. Pastevia is open source under the [MIT license](repo:LICENSE).

## Do I need an account? {#account}

No. Devices know each other from [pairing](/docs/pairing/), not from signing in.

## Does it work across networks? {#networks}

Yes, if you run your own relay. Pastevia does not offer a shared one. Read [send across networks](/docs/relay/).

## Where does my text go? {#where-data-goes}

Only to the devices you choose. On a LAN it goes straight between them. Through a relay it stays encrypted, and the relay cannot read it. Read [data on your device](/docs/data/).

## Which systems does it work on? {#platforms}

Windows 11 and the Chrome browser are supported today. macOS, Linux, Android and iOS are experimental. Read the [platform limits](/docs/platform-limits/).

# Fixing problems

## Why can't I find the other device? {#not-found}

Check that both are on the same network and that Windows has it set to Private. If it still does not show up, type the IP address yourself. Follow the [steps](/docs/troubleshooting/#not-found).

## Why does a device show as offline? {#offline}

Pastevia may be closed on that device, its IP address may have changed, or it may have unpaired yours. See [what to check](/docs/troubleshooting/#offline).

## Why do I have to press Send on iPhone? {#ios-manual}

The iOS app does not read the clipboard by itself, because several password managers on iPhone do not mark what they copy as secret. So Auto Sync on iOS can only receive. Read the [iOS limits](/docs/platform-limits/#ios).

## Why does the Android app have to stay open? {#android-foreground}

Android lets an app read the clipboard only while it is on screen, so Pastevia does not promise background sync. Read the [Android limits](/docs/platform-limits/#android).

## Why can't I use Auto Sync on Wayland? {#wayland}

Your desktop may not offer data-control, which the app needs to notice clipboard changes. You can still send and receive by hand. Read the [Linux limits](/docs/platform-limits/#linux).

## Why can't I connect to my relay? {#relay}

Check the address, the PIN and the device list in `allow.txt`, then restart the relay. Follow the [relay steps](/docs/troubleshooting/#relay).

## Why does Windows warn me during installation? {#smartscreen}

The installer is not code-signed yet. [Check the file](/docs/install/#verify) before you run it. If you still have doubts, don't install it.
