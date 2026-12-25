#!/usr/bin/env bash
# Write the patch file again, after a change of the Raylib copy. It needs Nix.
set -euo pipefail

cd "$(dirname "$0")/.."
patch=third_party/raylib-sys.patch
unaltered=$(nix build --no-link --print-out-paths .#checks.x86_64-linux.raylib-sys.unaltered)
work=$(mktemp -d)
trap 'rm "$work/a" "$work/b" "$work/patch"; rmdir "$work"' EXIT
ln -s "$unaltered" "$work/a"
ln -s "$PWD/third_party/raylib-sys" "$work/b"
{
    # The text in front of the first file tells what the patch is.
    sed '/^--- /,$d' "$patch"
    # 1 means that there are differences. The time of a file is no part of the patch.
    (cd "$work" && diff -ru a/ b/ || test $? = 1) | sed -E '/^diff /d; s/^(---|\+\+\+) ([^\t]*)\t.*/\1 \2/'
} > "$work/patch"
cat "$work/patch" > "$patch"
