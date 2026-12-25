#!/usr/bin/env bash
# Draw the scenes and compare them with the reference pictures.
# Usage: nix develop .#ci --command tools/capture.sh [--fit] [scene...]
# The pictures go to target/captures/v1 and target/captures/v2. "compare" has the new picture, the
# reference and the different pixels side by side.
set -eu
cd "$(dirname "$0")/.."
cargo build --quiet --package office-app --example capture
work=$(mktemp -d)
Xvfb -displayfd 3 -screen 0 1920x1080x24 -nolisten tcp 3>"$work/display" 2>"$work/log" &
server=$!
trap 'kill "$server"; wait "$server" || true' EXIT
until [ -s "$work/display" ]; do
    kill -0 "$server" 2>/dev/null || { cat "$work/log" >&2; exit 1; }
    sleep 0.05
done
options=()
while [ "${1:-}" = --fit ]; do
    options+=("$1")
    shift
done
DISPLAY=":$(cat "$work/display")" OFFICE_RESOURCES="$PWD" \
    target/debug/examples/capture "${options[@]}" clanker/spec/screenshots target/captures "$@"
