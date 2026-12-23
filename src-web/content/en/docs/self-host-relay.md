---

title: Run your own relay
summary: Install a relay with Docker or Podman and allow your devices to use it
---

A relay passes data between paired Pastevia devices that are on different networks. The app tries the LAN first and uses the relay only if that fails.

The relay sees the device ids that connect, which devices talk to each other, and when. It does not see the content of text or images, because the apps encrypt it end to end.

The commands below are for Docker on Linux. They also work with Podman, except where [Podman](#podman) says otherwise. Run every command in `~/pastevia-relay`, outside the repository, so the private key never ends up in git. `<repo>` is where the Pastevia repository is on that machine.

## 1. Create the relay's certificate {#certificate}

```sh
mkdir -p ~/pastevia-relay/config
cd ~/pastevia-relay
openssl ecparam -name prime256v1 -genkey -noout -out config/relay.key
openssl req -x509 -new -key config/relay.key -out config/relay.crt -days 3650 -subj "/CN=pastevia-relay"
: > config/allow.txt
```

The container runs as uid 65532, which must be able to read all three files:

```sh
chmod 600 config/relay.key
chmod 644 config/relay.crt config/allow.txt
sudo chown 65532:65532 config/relay.key config/relay.crt config/allow.txt
```

Keep `relay.key` secret. Don't commit it or put it in an image.

## 2. Build the image {#image}

```sh
docker build -t pastevia-relay <repo>/relay
```

## 3. Run it {#run}

```sh
docker run -d --name pastevia-relay --restart unless-stopped -p 47400:47400 -v "$PWD/config:/config:ro" pastevia-relay
```

Allow inbound TCP 47400 in the machine's firewall.

An empty `allow.txt` makes the relay refuse every device. You add yours in step 5.

## 4. Set it in the app {#app}

Read the relay's pin from the `pin` field of the `listening` line in the log:

```sh
docker logs pastevia-relay 2>&1 | grep listening
```

`openssl x509 -in config/relay.crt -outform der | sha256sum` gives the same value.

On every device, open Settings, find the relay section, enter `<host>:47400` and the pin, and save.

## 5. Allow your devices {#allow}

A device that is not on the list is refused, and the relay writes its full id to the log:

```sh
docker logs pastevia-relay 2>&1 | grep not-allowed
```

Copy the `device` value (64 hex characters) into `config/allow.txt`, one device per line. Text after the id can be the device's name:

```text
3f0c...e19a laptop
9b42...07d1 phone
```

The file now belongs to uid 65532, so edit it with `sudo`, for example `sudo nano config/allow.txt`, then restart with `docker restart pastevia-relay`. The relay reads `allow.txt` only when it starts, so restart after every change.

If the file cannot be read or a line is not an id, the relay does not start, and `docker logs` gives the line number.

## 6. Check its health {#health}

```sh
docker inspect --format '{{.State.Health.Status}}' pastevia-relay
```

It should say `healthy` about 30 seconds after starting. The health check uses HTTP on `127.0.0.1:47401` inside the container. Don't open that port to the outside.

## Options {#options}

Options after the image name replace the whole default set, so include `-cert -key -allow -health` too:

```sh
docker run -d --name pastevia-relay -p 47400:47400 -v "$PWD/config:/config:ro" pastevia-relay \
  -cert /config/relay.crt -key /config/relay.key -allow /config/allow.txt -health 127.0.0.1:47401 -max-per-ip 4
```

| Option        | Default                              | Meaning                                                                                                     |
| ------------- | ------------------------------------ | ----------------------------------------------------------------------------------------------------------- |
| `-addr`       | `:47400`                             | Address that accepts connections                                                                            |
| `-cert`       | (required)                           | The relay's PEM certificate                                                                                 |
| `-key`        | (required)                           | The relay's PEM private key                                                                                 |
| `-allow`      | `/config/allow.txt` in the image     | File of allowed device ids. Without it, any device can connect                                              |
| `-max-conns`  | `1024`                               | Most connections in total                                                                                   |
| `-max-per-ip` | `16`                                 | Most connections per source IP. IPv6 counts per /64, and a whole /48 gets at most a quarter of `-max-conns` |
| `-rate`       | `2097152`                            | Bytes per second per connection                                                                             |
| `-burst`      | `4194304`                            | Bytes that can be sent at once before the rate limit applies                                                |
| `-health`     | off (`127.0.0.1:47401` in the image) | Address of the HTTP health check (`GET /healthz`)                                                           |
| `-probe`      | -                                    | Calls a health URL once and exits with 0 on a 200                                                           |

Every number must be a positive integer.

### Web page for browsers (optional) {#web}

Turn it on with `-web` and give all four other options. If one is missing, or any is given without `-web`, the relay stops at start (exit 2):

| Option        | Meaning                                                                    |
| ------------- | -------------------------------------------------------------------------- |
| `-web`        | Address of the HTTPS listener, such as `:443`                              |
| `-web-cert`   | A PEM certificate browsers trust (not the certificate of port 47400)       |
| `-web-key`    | The PEM private key of that certificate                                    |
| `-web-root`   | Folder with the built web client                                           |
| `-web-origin` | Origin of the page, such as `https://relay.example`, with no path after it |

- `-web-root` must hold only built files. Every file there shares one origin, so it can reach the device key the browser stores
- Never put this listener behind a proxy that ends TLS. That proxy could change the page, and whoever controls the files controls the web client
- Browsers connect at `/v1/ws` and must be on the allow list like any other device. They share the connection, rate and idle limits of port 47400
- The page sends `Strict-Transport-Security` for 30 days. A browser that has opened it uses only HTTPS with this host until then
- Build the web client with `pnpm build:web` at the root of the repository, and use `dist-web/` as `-web-root`
- The first time you open the page, it shows the browser's device id (64 hex characters). Add it to `allow.txt` and restart the relay. Then press Pair a web browser in the desktop app and type the code into the page
- Accepted risk: whoever controls the files the relay serves can read every text and the key of the browser. End-to-end encryption protects against a relay that only passes data on, not against one whose `-web-root` was changed
- A pairing room lasts at most 2 minutes and carries at most 64 KiB in total. A device can open one room at a time. The relay disconnects a client after 3 attempts in total to join a wrong room or open one with a code already in use

## Podman {#podman}

- Build the image with `podman build --format docker -t pastevia-relay <repo>/relay`, because the OCI format drops `HEALTHCHECK`
- Rootless Podman with `-p` makes every client look like one IP address, so `-max-per-ip` becomes the limit for the whole relay. Use `--network host` instead of `-p 47400:47400`
- With rootless Podman, change the owner with `podman unshare chown 65532:65532 config/relay.key config/relay.crt config/allow.txt` instead of `sudo chown`, and edit `allow.txt` later with `podman unshare` instead of `sudo` (for example `podman unshare nano config/allow.txt`)
- With SELinux on, add `:Z` to the volume (`-v "$PWD/config:/config:ro,Z"`)
- `podman healthcheck run pastevia-relay` runs the health check at once

## Limits {#limits}

- Adding or removing a device needs a relay restart
- A `rejected` line in the log with `reason` set to `accept` means the system cannot take new connections for a moment, often because too many files are open (`ulimit -n`). The relay tries again by itself
- Whoever runs the relay sees device ids and when they talk, but not the content
- The relay does not store text to deliver later. A device that is not connected to it does not get what was sent through it
- Without `-allow`, anyone who can create a P-256 certificate can use the relay between their own devices, up to the rate limit
