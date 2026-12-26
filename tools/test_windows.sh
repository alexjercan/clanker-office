#!/usr/bin/env bash
# Run the tests for Windows in Wine. Start it in the `windows` shell of the flake.
# Wine gets its own prefix, and a microphone that is not real: once nothing, once a file.
set -euo pipefail

cd "$(dirname "$0")/.."
work=$PWD/target/wine-tests
python3 tools/fake_microphone.py "$work"
export WINEPREFIX=${WINEPREFIX:-$work/prefix} WINEDEBUG=${WINEDEBUG:--all} WINEDLLOVERRIDES=mscoree,mshtml=
# Without these folders and servers, Wine cannot use the real sound devices.
export XDG_RUNTIME_DIR=$work/runtime PULSE_SERVER=unix:$work/runtime/none ALSA_CONFIG_PATH=$work/none.conf

cargo test -p office-core -p office-harnesses -p office-mcp -p office-engine --lib
cargo test -p office-mcp --test browser
for microphone in none file; do
    # A Wine server that is still there has the old settings.
    wineserver -w
    ALSA_CONFIG_PATH=$work/$microphone.conf TEST_MICROPHONE=$microphone \
        cargo test -p office-harnesses --test windows
done
