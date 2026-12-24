#!/usr/bin/env bash
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
name=pastevia-server-check
cleanup() {
  docker logs "$name" 2>&1 | tail -n 20 || true
  docker rm -f "$name" >/dev/null 2>&1 || true
  sudo rm -rf "$work"
}
trap cleanup EXIT

cert() {
  openssl ecparam -name prime256v1 -genkey -noout -out "$1.key"
  openssl req -x509 -new -key "$1.key" -out "$1.crt" -days 1 -subj "/CN=$2" -addext "subjectAltName=DNS:$2"
}

mkdir "$work/config" "$work/data" "$work/shared"
cert "$work/config/server" accounts.test
cert "$work/client" client
echo '{"web":{"client_id":"check-client","client_secret":"check-secret"}}' >"$work/config/google.json"
chmod 755 "$work" "$work/config"
sudo chown -R 65532:65532 "$work/config" "$work/data" "$work/shared"

docker build -t pastevia-server "$root/src-server"
docker run -d --name "$name" -p 8443:8443 -p 47402:47402 \
  -v "$work/config:/config:ro" -v "$work/data:/data" -v "$work/shared:/shared" pastevia-server \
  -web :8443 -api :47402 -health 127.0.0.1:47403 -origin https://accounts.test:8443 \
  -cert /config/server.crt -key /config/server.key -google /config/google.json \
  -db /data/server.db -allow /shared/allow.txt \
  -relay-addr relay.test:47400 -relay-pin "$(printf 'ab%.0s' $(seq 32))"

for _ in $(seq 100); do
  docker logs "$name" 2>&1 | grep -q '"msg":"listening"' && break
  sleep 0.1
done

ask() {
  curl -sS --noproxy '*' --max-time 10 --resolve accounts.test:8443:127.0.0.1 --resolve accounts.test:47402:127.0.0.1 \
    --cacert "$work/server.crt" "$@"
}
sudo cp "$work/config/server.crt" "$work/server.crt"
sudo chmod 644 "$work/server.crt"
link=$(ask --cert "$work/client.crt" --key "$work/client.key" -d '{"name":"check"}' https://accounts.test:47402/v1/login |
  sed -n 's/.*"url":"\([^"]*\)".*/\1/p')
[ -n "$link" ] || { echo "server-container: no login link" >&2; exit 1; }
target=$(ask -o /dev/null -w '%{redirect_url}' "$link")
case $target in
https://accounts.google.com/*client_id=check-client*) ;;
*) echo "server-container: went to $target" >&2; exit 1 ;;
esac
if ask https://accounts.test:47402/v1/account >/dev/null 2>&1; then
  echo "server-container: answered without a device certificate" >&2
  exit 1
fi
sudo test -f "$work/shared/allow.txt"
docker cp "$name:/etc/ssl/certs/ca-certificates.crt" "$work/roots.crt"
grep -q 'BEGIN CERTIFICATE' "$work/roots.crt"

for _ in $(seq 60); do
  health=$(docker inspect --format '{{.State.Health.Status}}' "$name")
  [ "$health" = starting ] || break
  sleep 1
done
[ "$health" = healthy ] || { echo "server-container: health is $health" >&2; exit 1; }
echo "server-container: ok"
