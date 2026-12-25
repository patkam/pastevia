#!/usr/bin/env bash
set -euo pipefail

file=$1
out=$2
shift 2
key="$RUNNER_TEMP/only-for-this-test.key"
version=$(node -p "require('./src-core/tauri.conf.json').version")
pnpm tauri signer sign --private-key-path "$key" --password "" --app-version "$version" "$file"
echo "test" >"$RUNNER_TEMP/notes.md"
UPDATE_PUBKEY=$(cat "$key.pub") node .github/scripts/latest-json.mjs \
  "$RUNNER_TEMP/notes.md" http://127.0.0.1:4180 "${@/%/=$file}" >"$out"
rm "$file.sig"
