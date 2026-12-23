#!/usr/bin/env bash
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
app=${1:-/usr/bin/pastevia}
[ "$(id -u)" = 0 ] || exec sudo --preserve-env=PATH bash "$0" "$app"

work=$(mktemp -d)
pids=()
cleanup() {
  for p in "${pids[@]}"; do kill "$p" 2>/dev/null || true; done
  for d in a b lan; do
    ip netns pids "pv-$d" 2>/dev/null | xargs -r kill 2>/dev/null || true
    ip netns del "pv-$d" 2>/dev/null || true
  done
  rm -rf "$work"
}
trap cleanup EXIT

ip netns add pv-lan
ip -n pv-lan link add br0 type bridge mcast_snooping 0
ip -n pv-lan addr add 10.47.0.254/24 dev br0
ip -n pv-lan link set lo up
ip -n pv-lan link set br0 up
for d in a b; do
  case $d in a) n=1 ;; b) n=2 ;; esac
  ip netns add "pv-$d"
  ip -n pv-lan link add "port-$d" type veth peer name eth0 netns "pv-$d"
  ip -n pv-lan link set "port-$d" master br0 up
  ip -n "pv-$d" addr add "10.47.0.$n/24" dev eth0
  ip -n "pv-$d" link set lo up
  ip -n "pv-$d" link set eth0 up
  ip -n "pv-$d" route add default via 10.47.0.254
  mkdir -p "$work/$d/home"
  env XVFB_DISPLAY=":4$n" HOME="$work/$d/home" XDG_CONFIG_HOME="$work/$d/home/.config" LANG=C.UTF-8 LC_ALL=C.UTF-8 \
    TAURI_AUTOMATION=true TAURI_WEBVIEW_AUTOMATION=true \
    WEBKIT_DISABLE_DMABUF_RENDERER=1 WEBKIT_DISABLE_COMPOSITING_MODE=1 LIBGL_ALWAYS_SOFTWARE=1 \
    ip netns exec "pv-$d" bash "$here/linux-session.sh" x11 bash -c \
    'echo "$DISPLAY" >"$1/display"; exec WebKitWebDriver --host=0.0.0.0 --port=4444' bash "$work/$d" \
    >"$work/$d/log" 2>&1 &
  pids+=($!)
  for _ in $(seq 150); do
    [ -s "$work/$d/display" ] && break
    sleep 0.1
  done
  [ -s "$work/$d/display" ] || { cat "$work/$d/log" >&2; exit 1; }
done

ip netns exec pv-lan tcpdump -i br0 -U -w "$work/link.pcap" 'tcp port 47321 or tcp port 47322' 2>/dev/null &
pids+=($!)

if ! ip netns exec pv-lan node "$here/linux-two-apps.mjs" "$app" "$work"; then
  tail -n 30 "$work/a/log" "$work/b/log" >&2
  exit 1
fi
