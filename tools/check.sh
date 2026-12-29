#!/usr/bin/env bash
# The checks of the project. The logs go to target/check. Run only one at a time.
# Usage: tools/check.sh [--full]
# Without an option: the format, Clippy, the build and the tests of tools/smoke_tests.txt, only for
# Linux, one after the other and with a low priority.
# --full, for CI and a release: all builds, all tests, the tests in Wine, the packages and the pictures.
# It takes about six minutes and uses all cores.
set -u
cd "$(dirname "$0")/.."
full=false
case "$#:${1:-}" in
    0:) ;;
    1:--full) full=true ;;
    *)
        echo "usage: tools/check.sh [--full]" >&2
        exit 2
        ;;
esac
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

# Each test of the list must run one time, so a test with a new name does not get lost.
smoke() {
    local names passed limit=100
    mapfile -t names < <(grep -v -e '^#' -e '^$' tools/smoke_tests.txt)
    if [ "${#names[@]}" -gt "$limit" ]; then
        echo "tools/smoke_tests.txt has ${#names[@]} tests, and the limit is $limit"
        return 1
    fi
    ci cargo test --workspace --lib --bins --tests --no-fail-fast -- --exact "${names[@]}" 2>&1 |
        tee "$logs/smoke-run.log"
    [ "${PIPESTATUS[0]}" = 0 ] || return 1
    passed=$(awk '/^test result/{p+=$4} END{print p+0}' "$logs/smoke-run.log")
    [ "$passed" = "${#names[@]}" ] && return
    echo "tools/smoke_tests.txt has ${#names[@]} tests, but $passed passed. Not one time in the run:"
    sed -n 's/^test \(.*\) \.\.\. .*/\1/p' "$logs/smoke-run.log" | sort | uniq -u |
        comm -13 - <(printf '%s\n' "${names[@]}" | sort)
    return 1
}

quick() {
    step fmt ci cargo fmt --all --check
    step clippy ci cargo clippy --workspace --all-targets -- -D warnings
    step build ci cargo build -p office-app
    step smoke smoke
    count smoke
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

all() {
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
}

echo "tree $(git write-tree)"
if $full; then
    all
else
    renice -n 10 -p $$ >/dev/null
    ! command -v ionice >/dev/null || ionice -c 3 -p $$
    quick
fi
echo "tree $(git write-tree), $SECONDS seconds"
[ ! -e "$logs/failed" ]
