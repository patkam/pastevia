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

open "$app"
sleep 15
pid=$(pgrep -f "$binary")
echo "ok still running after 15 s, pid $pid"
kill "$pid"
