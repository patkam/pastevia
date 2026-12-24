#!/usr/bin/env bash
set -euo pipefail

mount=$(mktemp -d)
app="/Applications/Pastevia.app"

sw_vers
uname -m

hdiutil attach "$1" -nobrowse -readonly -mountpoint "$mount"
ditto "$mount/Pastevia.app" "$app"
hdiutil detach "$mount"

binary="$app/Contents/MacOS/$(defaults read "$app/Contents/Info" CFBundleExecutable)"
lipo -archs "$binary"
lipo "$binary" -verify_arch x86_64 arm64
defaults read "$app/Contents/Info" LSMinimumSystemVersion
codesign --verify --deep --strict --verbose=2 "$app"

windows() {
  osascript -e "tell application \"System Events\" to count windows of (first process whose unix id is $pid)"
}

wait_windows() {
  for _ in $(seq 30); do
    [ "$(windows)" = "$1" ] && return 0
    sleep 1
  done
  echo "expected $1 windows, found $(windows)"
  return 1
}

open "$app"
sleep 15
pid=$(pgrep -f "$binary")
wait_windows 1
echo "ok opens with one window, still running after 15 s"

osascript -e "tell application \"System Events\" to click (first button of window 1 of (first process whose unix id is $pid) whose subrole is \"AXCloseButton\")"
wait_windows 0
kill -0 "$pid"
echo "ok closing the window keeps the app running"

open "$app"
wait_windows 1
[ "$(pgrep -f "$binary")" = "$pid" ]
echo "ok opening again brings the same window back"

kill "$pid"
