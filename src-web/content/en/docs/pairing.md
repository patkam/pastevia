---

title: Pair devices
summary: Pair two devices with a code, type an IP address yourself, and unpair
---

Devices have to be paired before they can send to each other. You do this once per pair of devices.

## Pair on the same LAN {#lan}

1. Open Pastevia on both devices and go to **Devices**
2. On the first device, press **Wait for device**. It waits for 2 minutes
3. On the second device, press **Pair** next to the first device's IP address
4. Both devices show a 6-digit code. Compare them, then press **Codes match** on both

If the codes differ, or the other device shows no code, press **Don't match**. Another machine may be sitting between the two.

## Type an IP address yourself {#manual-ip}

If the other device is not in the list, type its address under **Devices** and press **Add**. An iPhone always needs this, because the iOS app does not search the LAN.

1. On the target computer, open Command Prompt and run `ipconfig`. Look for IPv4 Address
2. On the other device, enter `<IP>:47321`
3. Pair as described above

Home IP addresses can change. If sending stops working after a router restart, check the address again.

## Pair a web browser {#web}

You need a relay that serves the web page first. See [run your own relay](/docs/self-host-relay/).

1. Open the relay's web page. It shows the browser's device id. Add that id to `allow.txt` and wait about 5 seconds
2. In the desktop app, press **Pair a web browser**
3. Type the code from the app into the web page. It works once, within 2 minutes

## Unpair {#unpair}

Press **Unpair** on the device. Your device then refuses connections from it at once. If you lose a device, unpair it on every device it was paired with.
