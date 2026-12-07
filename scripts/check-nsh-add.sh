#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(cargo metadata --no-deps --format-version 1 | jq -er '.packages[] | select(.name == "nsh-connectivity") | .version')
package=$PWD/target/package/nsh-connectivity-$version
if [ ! -d "$package" ]; then
  [ -f "$package.crate" ] || { echo "missing $package.crate; run scripts/publish-crates.sh verify first" >&2; exit 1; }
  tar xzf "$package.crate" -C target/package
fi

app=$(mktemp -d)
trap 'rm -rf "$app"' EXIT
cd "$app"
echo '{ "name": "consumer", "id": "dev.supernsh.consumer", "entry": "App.tsx" }' > nsh.json
cat > App.tsx <<'TSX'
import { mount, Text } from "nsh";
import { Connectivity } from "nsh-connectivity";
import { memoryBackend } from "nsh-connectivity/memory";
import { rustBackend } from "nsh-connectivity/rust";

const connectivity = new Connectivity({ backend: memoryBackend() });
const label = `${typeof connectivity.refresh}:${typeof rustBackend}`;

mount(() => <Text>{label}</Text>);
TSX
nsh init .
nsh add --path "$package"
nsh check
grep -q 'snapshot(): Promise<NativeSnapshot>;' .nsh/types/nsh-connectivity/native.d.ts
grep -q 'watch(): Promise<void>;' .nsh/types/nsh-connectivity/native.d.ts
grep -q 'nextEvent(): Promise<boolean>;' .nsh/types/nsh-connectivity/native.d.ts
grep -q 'stopWatching(): void;' .nsh/types/nsh-connectivity/native.d.ts
nsh build
sed -i.bak 's/Connectivity/Connectivityy/g' App.tsx
if nsh check > check.log 2>&1; then echo "nsh check accepted a misspelled import" >&2; exit 1; fi
grep -q "Connectivityy" check.log
