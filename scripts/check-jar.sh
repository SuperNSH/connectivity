#!/usr/bin/env bash
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
JAR="$ROOT/android/nsh-connectivity.jar"
if [ ! -f "$JAR" ] || [ ! -f "$JAR.sources" ]; then
  echo "android/nsh-connectivity.jar is missing. Run scripts/build-jar.sh." >&2
  exit 1
fi
if [ "$("$ROOT/scripts/jar-sources.sh")" != "$(cat "$JAR.sources")" ]; then
  echo "android/nsh-connectivity.jar is stale: its sources changed since it was built. Run scripts/build-jar.sh." >&2
  exit 1
fi
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
cp "$JAR" "$WORK/committed.jar"
cp "$JAR.sources" "$WORK/committed.sources"
"$ROOT/scripts/build-jar.sh" >/dev/null
mkdir -p "$WORK/a" "$WORK/b"
(cd "$WORK/a" && unzip -q "$WORK/committed.jar")
(cd "$WORK/b" && unzip -q "$JAR")
cp "$WORK/committed.jar" "$JAR"
cp "$WORK/committed.sources" "$JAR.sources"
if ! diff -r -x META-INF "$WORK/a" "$WORK/b"; then
  echo "android/nsh-connectivity.jar is stale: its classes differ from the sources. Run scripts/build-jar.sh." >&2
  exit 1
fi
echo "android/nsh-connectivity.jar matches its sources"
