#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

binary=$(cargo test -p nsh-connectivity --test linux_netns --no-run --message-format=json \
  | jq -r 'select(.reason == "compiler-artifact" and .target.name == "linux_netns") | .executable')
name=connectivity-$$
sudo ip netns add "$name"
trap 'sudo ip netns del "$name"' EXIT
sudo ip netns exec "$name" ip link set lo up
sudo ip netns exec "$name" "$binary" --ignored --test-threads=1
