#!/usr/bin/env bash
set -euo pipefail

here=$1
exec >/tmp/side.log 2>&1
export XVFB_DISPLAY=:42 HOME=/root/pv XDG_CONFIG_HOME=/root/pv/.config LANG=C.UTF-8 LC_ALL=C.UTF-8 \
  TAURI_AUTOMATION=true TAURI_WEBVIEW_AUTOMATION=true \
  WEBKIT_DISABLE_DMABUF_RENDERER=1 WEBKIT_DISABLE_COMPOSITING_MODE=1 LIBGL_ALWAYS_SOFTWARE=1
mkdir -p "$HOME"
tcpdump -i eth0 -U -w /tmp/link.pcap 'tcp port 47321 or tcp port 47322' 2>/dev/null &
exec bash "$here/linux-session.sh" x11 WebKitWebDriver --host=0.0.0.0 --port=4444
