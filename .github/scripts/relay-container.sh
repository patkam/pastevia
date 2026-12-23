#!/usr/bin/env bash
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
name=pastevia-relay-check
test_pid=
cleanup() {
  [ -z "$test_pid" ] || kill "$test_pid" 2>/dev/null || true
  docker logs "$name" 2>&1 | tail -n 20 || true
  docker rm -f "$name" >/dev/null 2>&1 || true
  sudo rm -rf "$work"
}
trap cleanup EXIT

mkdir "$work/config"
openssl ecparam -name prime256v1 -genkey -noout -out "$work/config/relay.key"
openssl req -x509 -new -key "$work/config/relay.key" -out "$work/config/relay.crt" -days 1 -subj "/CN=pastevia-relay"
pin=$(openssl x509 -in "$work/config/relay.crt" -outform der | sha256sum | cut -d' ' -f1)
chmod 600 "$work/config/relay.key"

docker build -t pastevia-relay "$root/relay"

if [ "${1:-}" = app ]; then
  (cd "$root/src-core" && cargo test --lib --no-run)
  (
    cd "$root/src-core"
    PV29_ADDR=127.0.0.1:47400 PV29_PIN=$pin PV29_ALLOW="$work/allow.txt" \
      exec cargo test --lib through_running_relay -- --ignored --nocapture
  ) &
  test_pid=$!
  for _ in $(seq 300); do
    [ -s "$work/allow.txt" ] && break
    sleep 0.1
  done
  [ -s "$work/allow.txt" ] || { echo "relay-container: the test wrote no allow list" >&2; exit 1; }
  cp "$work/allow.txt" "$work/config/allow.txt"
else
  : >"$work/config/allow.txt"
fi

chmod 644 "$work/config/relay.crt" "$work/config/allow.txt"
chmod 755 "$work" "$work/config"
sudo chown 65532:65532 "$work/config/relay.key" "$work/config/relay.crt" "$work/config/allow.txt"
docker run -d --name "$name" -p 47400:47400 -v "$work/config:/config:ro" pastevia-relay

for _ in $(seq 100); do
  docker logs "$name" 2>&1 | grep -q '"msg":"listening"' && break
  sleep 0.1
done
docker logs "$name" 2>&1 | grep '"msg":"listening"' | grep -q "\"pin\":\"$pin\""

openssl ecparam -name prime256v1 -genkey -noout -out "$work/client.key"
openssl req -x509 -new -key "$work/client.key" -out "$work/client.crt" -days 1 -subj "/CN=client"
client=$(openssl x509 -in "$work/client.crt" -outform der | sha256sum | cut -d' ' -f1)
sleep 1 | timeout 10 openssl s_client -connect 127.0.0.1:47400 -tls1_3 -alpn pastevia-relay/1 \
  -cert "$work/client.crt" -key "$work/client.key" >/dev/null 2>&1 || true
docker logs "$name" 2>&1 | grep '"reason":"not-allowed"' | grep -q "\"device\":\"$client\""

if [ -n "$test_pid" ]; then
  wait "$test_pid"
  test_pid=
fi

for _ in $(seq 60); do
  health=$(docker inspect --format '{{.State.Health.Status}}' "$name")
  [ "$health" = starting ] || break
  sleep 1
done
[ "$health" = healthy ] || { echo "relay-container: health is $health" >&2; exit 1; }
echo "relay-container: ok"
