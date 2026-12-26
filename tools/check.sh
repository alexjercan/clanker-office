#!/usr/bin/env bash
# All builds, tests, package tests and pictures. It takes about six minutes and uses all cores,
# so run only one at a time. The logs go to target/check.
# Usage: tools/check.sh
set -u
cd "$(dirname "$0")/.."
logs=target/check
mkdir -p "$logs"
rm -f "$logs/failed"
ci() { nix develop .#ci --command "$@"; }
windows() { nix develop .#windows --command "$@"; }

# Run a command with a log, and tell its result.
step() {
    local name=$1
    shift
    if "$@" >"$logs/$name.log" 2>&1; then
        echo "ok      $name"
    else
        echo "FAILED  $name: $logs/$name.log"
        echo "$name" >>"$logs/failed"
    fi
}

count() {
    awk -v name="$1" '/^test result/{p+=$4;f+=$6;i+=$8}
        END{print "        " name ": " p+0 " passed, " f+0 " failed, " i+0 " ignored"}' "$logs/$1.log"
}

builds() {
    step raylib nix build .#checks.x86_64-linux.raylib-sys --no-link
    for package in office windows appimage; do
        step "build-$package" nix build ".#$package" -o "target/result-$package"
    done
}

linux() {
    step clippy ci cargo clippy --workspace --all-targets -- -D warnings
    step test ci cargo test --workspace --no-fail-fast
    count test
    step fake ci cargo build -p office-harnesses --example fake_claude
}

wine() {
    step windows-clippy windows cargo clippy --workspace -- -D warnings
    step windows-test windows tools/test_windows.sh
    count windows-test
    step windows-fake windows cargo build -p office-harnesses --example fake_claude
}

# The number of different pixels for each picture that has a reference. The clock of the wall changes
# with the time, so its place does not count.
scenes() {
    local all=0 different=0 file reference size mask pixels
    for file in target/captures/v1/*.png; do
        reference=clanker/spec/screenshots/$(basename "$file")
        [ -f "$reference" ] || continue
        size=$(identify -format '%wx%h' "$file")
        mask=()
        [ "$size" = 960x512 ] && mask=(-fill black -draw 'rectangle 480,0 543,63')
        pixels=$(magick \( "$reference" -crop "$size+0+0" +repage -alpha off "${mask[@]}" \) \
            \( "$file" -alpha off "${mask[@]}" \) -compose difference -composite -separate \
            -evaluate-sequence max -threshold 0 -format '%[fx:round(mean*w*h)]' info: 2>&1)
        all=$((all + 1))
        [ "$pixels" = 0 ] && continue
        different=$((different + 1))
        echo "$pixels $(basename "$file")"
    done
    echo "$different of $all scenes are different from the reference"
}

echo "tree $(git write-tree)"
step fmt ci cargo fmt --all --check &
builds &
linux &
wine &
wait
fake=target/debug/examples/fake_claude
windows_fake=target/x86_64-pc-windows-gnu/debug/examples/fake_claude.exe
step package-nix ci python3 tools/test_package.py nix target/result-office $fake &
step package-appimage ci python3 tools/test_package.py appimage target/result-appimage $fake &
step package-windows windows python3 tools/test_package.py windows target/result-windows $windows_fake &
wait
step capture ci tools/capture.sh
export -f scenes
step scenes ci bash -c scenes
tail -n 1 "$logs/scenes.log"
echo "tree $(git write-tree), $SECONDS seconds"
[ ! -e "$logs/failed" ]
