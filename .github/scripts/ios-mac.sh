#!/usr/bin/env bash
set -euo pipefail

APPLE_SIGNING_IDENTITY=- pnpm tauri build --debug --target aarch64-apple-darwin --bundles app
ditto src-core/target/aarch64-apple-darwin/debug/bundle/macos/Pastevia.app /Applications/Pastevia.app
source .github/scripts/ios-simulator.sh

node .github/scripts/ios-mac.mjs &
trap 'kill %1' EXIT

cd "$apple/share-ui-test"
xcodegen generate
xcodebuild test -project ShareUITest.xcodeproj -scheme ShareUITest \
  -destination "id=$device" -derivedDataPath "$work/build" -resultBundlePath "$work/result.xcresult" \
  -only-testing:ShareUITests/PairUITests
