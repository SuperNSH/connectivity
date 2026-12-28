#!/usr/bin/env bash
set -euo pipefail
apk=$1
app=dev.supernsh.connectivity.e2e

start() {
  adb shell am force-stop "$app"
  adb logcat -c
  adb shell monkey -p "$app" -c android.intent.category.LAUNCHER 1 > /dev/null
}

seen() {
  local pattern=$1 seconds=$2
  for _ in $(seq "$seconds"); do
    if adb logcat -d -s nsh | grep -E -m1 -- "$pattern"; then return 0; fi
    sleep 1
  done
  echo "::error::no log line matched: $pattern"
  adb logcat -d -s nsh | tail -n 60
  return 1
}

adb install -r "$apk"
adb shell cmd location set-location-enabled true || true
start

echo "== the first delivery learns reachability without refresh"
seen 'E2E first .*"isInternetReachable":"reachable"' 120
seen 'E2E first .*"ssid":null' 5
seen 'E2E first .*"ipAddress":"[0-9a-f.:]+"' 5
seen 'E2E second .*"isInternetReachable":"reachable"' 30

echo "== turning the radios off reaches both instances"
adb logcat -c
adb shell svc wifi disable
adb shell svc data disable
seen 'E2E first .*"connectionType":"none"' 90
seen 'E2E second .*"connectionType":"none"' 30

echo "== mobile data comes back as cellular"
adb logcat -c
adb shell svc data enable
seen 'E2E first .*"connectionType":"cellular".*"isInternetReachable":"reachable"' 120
seen 'E2E first .*"carrier":"[^"]+' 5
seen 'E2E first .*"isConnectionExpensive":true' 5

echo "== wifi comes back"
adb logcat -c
adb shell svc wifi enable
seen 'E2E first .*"connectionType":"wifi"' 120

echo "== an app that already holds location gets the network name"
adb shell pm grant "$app" android.permission.ACCESS_FINE_LOCATION
start
seen 'E2E first .*"connectionType":"wifi".*"ssid":"[^"<]+"' 120
seen 'E2E first .*"bssid":"[0-9a-f]{2}(:[0-9a-f]{2}){5}"' 5
seen 'E2E first .*"strength":[0-9]+' 5
seen 'E2E first .*"frequencyMhz":[0-9]+' 5
seen 'E2E first .*"linkSpeedMbps":[0-9]+' 5
