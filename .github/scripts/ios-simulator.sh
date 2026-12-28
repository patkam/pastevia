#!/usr/bin/env bash
set -euo pipefail

apple=src-core/gen/apple
work=$RUNNER_TEMP/ios
mkdir -p "$apple/Externals" "$apple/assets" "$work"

(cd "$apple" && xcodegen generate)
pnpm tauri ios build --target aarch64-sim --debug --ci
app=$(find "$apple/build" -type d -name Pastevia.app | head -n 1)
test -n "$app"
codesign -f -s - --entitlements "$apple/pastevia_share/pastevia_share.entitlements" "$app/PlugIns/pastevia_share.appex"
codesign -f -s - --entitlements "$apple/pastevia_iOS/pastevia_iOS.entitlements" "$app"

device=$(xcrun simctl create pastevia-share "iPhone 16")
xcrun simctl boot "$device"
xcrun simctl bootstatus "$device" -b >/dev/null
xcrun simctl list devices booted
xcrun simctl install "$device" "$app"
