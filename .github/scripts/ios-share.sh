#!/usr/bin/env bash
set -euo pipefail

apple=src-core/gen/apple
work=$RUNNER_TEMP/ios-share
mkdir -p "$work/site" "$apple/Externals" "$apple/assets"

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

echo '<!doctype html><title>page</title><h1>pastevia-test page</h1>' >"$work/site/page.html"
python3 -m http.server 8099 --bind 127.0.0.1 --directory "$work/site" >/dev/null 2>&1 &
trap 'kill %1' EXIT

cd "$apple/share-ui-test"
xcodegen generate
xcodebuild test -project ShareUITest.xcodeproj -scheme ShareUITest \
  -destination "id=$device" -derivedDataPath "$work/build" -resultBundlePath "$work/result.xcresult" \
  -test-iterations 3
