#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

udid=$(xcrun simctl list devices available -j | python3 -I -c '
import json, sys
devices = json.load(sys.stdin)["devices"]
print(next(d["udid"] for runtime, items in sorted(devices.items(), reverse=True) if "iOS" in runtime for d in items if "iPhone" in d["name"]))')
xcrun simctl boot "$udid"
xcrun simctl bootstatus "$udid"

binaries=$(cargo test -p nsh-connectivity --target aarch64-apple-ios-sim --no-run --message-format=json \
  | jq -r 'select(.reason == "compiler-artifact" and .executable != null and .profile.test) | .executable')
for binary in $binaries; do
  xcrun simctl spawn "$udid" "$binary"
  case $(basename "$binary") in
    live-*) SIMCTL_CHILD_CONNECTIVITY_IFACE="$CONNECTIVITY_IFACE" xcrun simctl spawn "$udid" "$binary" --ignored ;;
  esac
done
