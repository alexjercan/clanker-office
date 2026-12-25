# Development

All commands use fish, and start in the root of the repository. Nix gives all tools.

## Build and run

```fish
nix build .#office -o target/result-office
nix run . -- ~/path/to/project
```

For work on the code, use the debug build. It finds its files through `OFFICE_RESOURCES`:

```fish
nix develop
env OFFICE_RESOURCES=$PWD cargo run -p office-app -- ~/path/to/project
```

Nix sees only the files that Git tracks. Use `git add` for a new file before a Nix build.

## Checks

The `ci` shell draws without a graphics card.

```fish
nix develop .#ci --command cargo fmt --all --check
nix develop .#ci --command cargo clippy --workspace --all-targets -- -D warnings
nix develop .#ci --command cargo test --workspace
```

The tests use fake CLIs and private folders. They do not start the CLIs of the user and do not
change the state of the user. The window tests start the real app in an X server without a screen.
Their pictures go to `target/captures/window`:

```fish
nix develop .#ci --command cargo test -p office-app --test window
```

## Compare with the reference pictures

```fish
nix develop .#ci --command tools/capture.sh
nix develop .#ci --command tools/capture.sh clock-office whiteboard-list
```

Without names, the tool draws all scenes. The pictures go to `target/captures/v1` (old room) and
`target/captures/v2` (new room). The folder `compare` has the new picture, the reference and the
different pixels side by side.

## Windows

The `windows` shell compiles for x86-64 Windows and starts the tests in Wine:

```fish
set -x WINEPREFIX $PWD/target/wine
nix develop .#windows --command cargo clippy --workspace -- -D warnings
nix develop .#windows --command cargo test -p office-core -p office-harnesses --lib --test windows
```

## Packages

```fish
nix build .#appimage -o target/result-appimage
nix build .#windows -o target/result-windows
```

- `appimage`: one file for x86-64 Linux without Nix. It needs user namespaces. It draws with the
  processor, because it cannot use the graphics driver of the other system. Without FUSE, start it
  with `APPIMAGE_EXTRACT_AND_RUN=1`. It then unpacks about 800 MB to `$TMPDIR` at each start.
- `windows`: a ZIP for x86-64 Windows. Start `Office\bin\office.exe`. The state goes to
  `%LOCALAPPDATA%\clanker-office-v2`. Browser review and dictation are not available.

This starts a package from another folder, hires an agent and gets an answer of a fake Claude Code:

```fish
nix develop .#ci --command cargo build -p office-harnesses --example fake_claude
nix develop .#ci --command python3 tools/test_package.py nix target/result-office target/debug/examples/fake_claude
nix develop .#ci --command python3 tools/test_package.py appimage target/result-appimage target/debug/examples/fake_claude

nix develop .#windows --command cargo build -p office-harnesses --example fake_claude
nix develop .#windows --command python3 tools/test_package.py windows target/result-windows target/x86_64-pc-windows-gnu/debug/examples/fake_claude.exe
```

This measures the CPU time while nobody uses the app. It takes about eight minutes:

```fish
nix develop .#ci --command python3 tools/measure_idle.py target/result-office target/debug/examples/fake_claude
```

## Generated files

`tools/gen_assets.py` makes the pictures and `tools/gen_sfx.py` makes the sounds. Change the tool,
not the files.
