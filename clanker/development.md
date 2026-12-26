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

## Codex and Copilot

`nix run .` also has the CLIs of Codex and GitHub Copilot. An own installation on `PATH` comes first. The
package `office`, the AppImage and the Windows ZIP do not have them. Sign in one time:

```fish
nix run .#codex -- login
nix run .#copilot -- login
```

They come from their own input, so a newer version does not change the fonts of the app:

```fish
nix flake update nixpkgs-clis
```

## Checks

This runs all checks: builds, tests on Linux and in Wine, packages and pictures. It takes about six
minutes and uses all cores, so run only one at a time. The logs go to `target/check`:

```fish
tools/check.sh
```

For a single part, use the commands below. The `ci` shell draws without a graphics card.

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

The window tests need `clanker-office-design-host` next to `office`. A test of the workspace builds
it. For one crate, build it first: `cargo build -p office-mcp --bin clanker-office-design-host`.

## Input

The window thread reads the input and draws, because Raylib is not thread-safe. All slow work has its
own threads: files, CLIs, speech, sounds and pictures. Keep it so.

- A click, a key or a step of the wheel gets the next frame at once. A move of the pointer waits for
  the pace of 60 pictures in a second.
- Each event has its own frame of the app. The app draws one time after the last one.
- If the picture stays the same, the app does not draw.

This tool counts lost clicks, wheel steps and characters of a package, and it measures the time from
an action to the new picture. It takes about two minutes:

```fish
nix develop .#ci --command cargo build -p office-harnesses --example fake_claude
nix develop .#ci --command python3 tools/measure_input.py target/result-office target/debug/examples/fake_claude
```

Other programs on the computer make the times longer. Compare two packages at the same load.

## Raylib

The app uses the crate `raylib`. Its crate `raylib-sys` has the C sources, and the original loses
input: a button that goes down and up between two looks at the input is no click. So the workspace
uses an altered copy in `third_party/raylib-sys`. All changes have the mark `ALTERED`, and
`third_party/raylib-sys.patch` has them too:

- One look shows one change of a button at its place, or one key with its characters. The rest waits
  for the next look.
- The steps of the wheel are added.
- A clipboard without text gives an empty text. If its owner does not answer, the app waits half a
  second and not for ever.

To change the copy, edit it and mark the change. Cargo does not see a change of a C file, so touch
the build script. Then write the patch again and check it:

```fish
touch third_party/raylib-sys/build.rs
tools/raylib_patch.sh
nix build --no-link .#checks.x86_64-linux.raylib-sys
```

The check takes the crate from crates.io, removes the files that the build does not need, applies the
patch and compares the result with the copy. The list of these files is in `nix/raylib.nix`.

For a new version of `raylib`, put its `raylib-sys` into the folder, remove the files of the list,
apply the patch, and change the version and the hash in `nix/raylib.nix`.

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
nix develop .#windows --command cargo clippy --workspace -- -D warnings
nix develop .#windows --command tools/test_windows.sh
```

Wine gets its own prefix in `target/wine-tests`. It never opens your microphone: ALSA gives it a file.
The registry keys of the tests are not below the keys of the browsers.

## Packages

```fish
nix build .#appimage -o target/result-appimage
nix build .#windows -o target/result-windows
```

- `appimage`: one file for x86-64 Linux without Nix. It needs user namespaces. It draws with the
  processor, because it cannot use the graphics driver of the other system. Without FUSE, start it
  with `APPIMAGE_EXTRACT_AND_RUN=1`. It then unpacks about 800 MB to `$TMPDIR` at each start.
- `windows`: a ZIP for x86-64 Windows. Start `Office\bin\office.exe`. The state goes to
  `%LOCALAPPDATA%\clanker-office-v2`.
  - Dictation records the default input of Windows. If Windows does not open the microphone, let
    desktop apps use it in **Settings > Privacy & security > Microphone**.
  - Browser review uses `clanker-office-design-host.exe` in the same folder. Office writes its current
    path for the browsers at each start, so start Office again after you move the folder. See
    [Browser extension](browser-extension.md).

This starts a package from another folder, hires an agent and gets an answer of a fake Claude Code.
Then it sends a comment through the browser host. On Windows, it also dictates a message:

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

## Migrate to-do metadata

Close Office before you run the standalone tool. On Linux, each project's saved
file is in `$XDG_STATE_HOME/clanker-office-v2` or `~/.local/state/clanker-office-v2`.
On Windows, look in `%LOCALAPPDATA%\clanker-office-v2`. Supply the path to
`floor.json` in the project folder under that state directory.

```fish
nix develop --command cargo run -p office-core --bin migrate-todo-metadata -- "/path/to/project-state/floor.json"
nix develop --command cargo run -p office-core --bin migrate-todo-metadata -- --apply "/path/to/project-state/floor.json"
```

The first command checks the file. The second saves the original as
`floor.json.v1.bak` and replaces `floor.json` with version 2. Each existing
to-do starts with normal priority and an empty tag list. Keep the backup if
you need to use the file with the old app. Office must be closed when you
restore the backup.

## Generated files

`tools/gen_assets.py` makes the pictures and `tools/gen_sfx.py` makes the sounds. Change the tool,
not the files.
