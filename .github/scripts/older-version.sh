#!/usr/bin/env bash
set -euo pipefail

key="$RUNNER_TEMP/only-for-this-test.key"
[ -f "$key" ] || pnpm tauri signer generate --ci --password "" --write-keys "$key" >/dev/null
node - "$key.pub" >"$RUNNER_TEMP/old.json" <<'JS'
const { readFileSync } = require("node:fs");
const pubkey = readFileSync(process.argv[2], "utf8").trim();
const updater = {
  endpoints: ["http://127.0.0.1:4180/latest.json"],
  pubkey,
  dangerousInsecureTransportProtocol: true,
};
console.log(JSON.stringify({ version: "0.1.0", plugins: { updater } }));
JS
