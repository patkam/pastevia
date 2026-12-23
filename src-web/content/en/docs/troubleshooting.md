---

title: Troubleshooting
summary: Device not found, offline, pairing failed, or relay not connecting
---

## The other device is not found {#not-found}

1. Check that Pastevia is open on both devices and they are on the same network. Guest Wi-Fi often hides devices from each other
2. On Windows, set the network to Private. The installer does not open the firewall on Public or Domain networks
3. Check that an antivirus or another firewall is not blocking UDP 5353
4. If it still does not show up, [type the IP address yourself](/docs/pairing/#manual-ip)

## A device shows as offline {#offline}

- Open Pastevia on the target device. On a phone, keep the app open
- Check that the target device can receive on TCP 47321
- If you typed an IP address, check that it is still the same
- If the other device has unpaired this one, it can also show as offline. Pair again

## Pairing fails {#pairing-failed}

- The device that pressed **Wait for device** waits only 2 minutes. Start again if it ran out
- If it says port 47322 is in use, close the program that uses it, or another copy of Pastevia that is still open
- If the codes differ, don't confirm. Start again, and if they keep differing, move to a network you trust

## The relay does not connect {#relay}

1. Check that the relay is running, as in [run your own relay](/docs/self-host-relay/)
2. Check the address and PIN in Settings. The PIN changes when the relay's certificate changes
3. Check that the device's id is in `allow.txt`, then restart the relay. It reads the file only when it starts
4. Check that the server's firewall allows TCP 47400

## Still stuck {#report}

[Open an issue](https://github.com/patkam/pastevia/issues/new/choose) in Thai or English. Don't include clipboard content, pairing codes or keys.
