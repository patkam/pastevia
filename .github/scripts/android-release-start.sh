#!/usr/bin/env bash
set -euo pipefail

apk=$1
app=com.pastevia.app
adb uninstall "$app" >/dev/null 2>&1 || true
adb install "$apk"
adb logcat -c
adb shell am start -W -n "$app/.MainActivity"

seen=
for _ in $(seq 30); do
  adb shell uiautomator dump /sdcard/pastevia.xml >/dev/null 2>&1 || true
  seen=$(adb shell cat /sdcard/pastevia.xml 2>/dev/null || true)
  grep -q "No paired devices yet" <<<"$seen" && break
  sleep 2
done
adb logcat -d -b crash | tee crash.txt
adb shell pidof "$app"
if grep -q "$app" crash.txt; then exit 1; fi
grep -q "No paired devices yet" <<<"$seen" || { echo "android-release-start: the page did not appear" >&2; exit 1; }
if grep -q "key store" <<<"$seen"; then exit 1; fi
echo "android-release-start: ok"
