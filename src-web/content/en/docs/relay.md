---

title: Send across networks
summary: How a relay works, what it can see and what it cannot
---

Devices on different networks can reach each other through a relay, a program you run on your own server. Pastevia does not offer a shared relay.

## The order of sending {#order}

The app always tries your LAN first and uses the relay only if that fails. A text that arrives both ways is shown once.

The relay does not store text to deliver later. If the target device is not connected, the text does not arrive.

## End-to-end encryption {#e2ee}

The two devices set up a TLS 1.3 connection with each other through the relay, and accept only the certificates of devices they are paired with. The relay has neither side's keys, so it only sees encrypted data.

| The relay sees                   | The relay does not see        |
| -------------------------------- | ----------------------------- |
| Each device's id                 | The content of text or images |
| Which devices talk to each other | Any device's keys             |
| When data is sent, and its size  |                               |

## The web browser exception {#web}

Whoever controls a relay that serves the web page can change that page to read the browser's texts and keys. Use the web client only with a relay run by someone you trust.

## Set it up in the app {#settings}

Open **Settings**, find the relay section, enter the address and PIN from whoever runs the relay, and press **Save relay**. Do the same on every device. If you don't have a relay, see [run your own relay](/docs/self-host-relay/).
