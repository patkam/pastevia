#!/usr/bin/env bash
set -euo pipefail

source .github/scripts/ios-simulator.sh
mkdir -p "$work/site"

echo '<!doctype html><title>page</title><h1>pastevia-test page</h1>' >"$work/site/page.html"
python3 -m http.server 8099 --bind 127.0.0.1 --directory "$work/site" >/dev/null 2>&1 &
trap 'kill %1' EXIT

cd "$apple/share-ui-test"
xcodegen generate
xcodebuild test -project ShareUITest.xcodeproj -scheme ShareUITest \
  -destination "id=$device" -derivedDataPath "$work/build" -resultBundlePath "$work/result.xcresult" \
  -only-testing:ShareUITests/ShareUITests -test-iterations 3
