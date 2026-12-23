#!/usr/bin/env bash
set -euo pipefail

kind=$1
shift
run=$(mktemp -d)
chmod 700 "$run"
export XDG_RUNTIME_DIR=$run
export XDG_DATA_HOME=$run/data
unset WAYLAND_DISPLAY DISPLAY
pids=()
cleanup() {
  for p in "${pids[@]}"; do kill "$p" 2>/dev/null || true; done
  rm -rf "$run"
}
trap cleanup EXIT

case "$kind" in
  x11)
    Xvfb ${XVFB_DISPLAY:-} -displayfd 5 -screen 0 1024x768x24 -nolisten tcp 5>"$run/display" 2>/dev/null &
    pids+=($!)
    for _ in $(seq 100); do
      [ -s "$run/display" ] && break
      sleep 0.1
    done
    [ -s "$run/display" ] || { echo "linux-session: Xvfb did not start" >&2; exit 1; }
    export DISPLAY=:$(tr -d '[:space:]' <"$run/display")
    ;;
  sway)
    WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman sway -c /dev/null >/dev/null 2>&1 &
    pids+=($!)
    for _ in $(seq 100); do
      sock=$(find "$run" -maxdepth 1 -name 'wayland-*' ! -name '*.lock' | head -n1)
      [ -n "$sock" ] && break
      sleep 0.1
    done
    [ -n "${sock:-}" ] || { echo "linux-session: sway socket did not appear" >&2; exit 1; }
    export WAYLAND_DISPLAY=${sock##*/}
    ;;
  weston)
    weston --backend=headless --socket=pv-weston --idle-time=0 >/dev/null 2>&1 &
    pids+=($!)
    for _ in $(seq 100); do
      [ -e "$run/pv-weston" ] && break
      sleep 0.1
    done
    [ -e "$run/pv-weston" ] || { echo "linux-session: weston socket did not appear" >&2; exit 1; }
    export WAYLAND_DISPLAY=pv-weston
    ;;
  *)
    echo "usage: linux-session.sh x11|sway|weston command..." >&2
    exit 2
    ;;
esac

exec dbus-run-session -- bash -c 'printf pv17-test | gnome-keyring-daemon --unlock --components=secrets >/dev/null && exec "$@"' bash "$@"
