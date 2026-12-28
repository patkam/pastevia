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

uitest() {
  rm -rf "$work/result.xcresult"
  xcodebuild test -project ShareUITest.xcodeproj -scheme ShareUITest \
    -destination "id=$device" -derivedDataPath "$work/build" -resultBundlePath "$work/result.xcresult" "$@" && return
  xcrun simctl spawn "$device" log show --last 4m --style compact \
    --predicate 'process == "Pastevia" OR process BEGINSWITH "com.apple.WebKit" OR (process == "runningboardd" AND eventMessage CONTAINS "WebKit")' |
    grep -iE " (E|F) |terminat|crash|unresponsive|jetsam|suspend|provisional|didFinish|didFail" | cut -c 1-300 | tail -n 400
  return 1
}
