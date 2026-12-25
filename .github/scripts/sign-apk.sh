#!/usr/bin/env bash
set -euo pipefail

unsigned=$1
signed=$2
: "${ANDROID_KEYSTORE:?}" "${ANDROID_KEYSTORE_PASSWORD:?}"

tools=$(find "$ANDROID_HOME/build-tools" -mindepth 1 -maxdepth 1 | sort -V | tail -n 1)
store=$(mktemp)
trap 'rm -f "$store"' EXIT
base64 --decode --ignore-garbage <<<"$ANDROID_KEYSTORE" >"$store"

"$tools/zipalign" -c -P 16 4 "$unsigned"
"$tools/apksigner" sign --ks "$store" --ks-key-alias pastevia \
  --ks-pass env:ANDROID_KEYSTORE_PASSWORD --out "$signed" "$unsigned"
rm -f "$signed.idsig"
"$tools/apksigner" verify --print-certs "$signed"
