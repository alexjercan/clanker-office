# The Windows package, built on Linux with MinGW, and a shell for work on it.
{inputs, ...}: {
  perSystem = {
    config,
    self',
    pkgs,
    lib,
    system,
    keepRaylib,
    ...
  }: let
    target = "x86_64-pc-windows-gnu";
    # The Rust standard library for this target uses the same C runtime.
    mingw = pkgs.pkgsCross.mingw-msvcrt-x86_64;
    compiler = mingw.stdenv.cc;
    toolchain = config.rust-project.toolchain.override (old: {
      targets = (old.targets or []) ++ [target];
    });
    craneLib = (inputs.rust-flake.inputs.crane.mkLib pkgs).overrideToolchain toolchain;
    # The raylib crate builds C sources, and it reads the C headers of the target.
    environment = {
      CARGO_BUILD_TARGET = target;
      CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER = "wine";
      CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = "${compiler}/bin/${compiler.targetPrefix}cc";
      CC_x86_64_pc_windows_gnu = "${compiler}/bin/${compiler.targetPrefix}cc";
      CXX_x86_64_pc_windows_gnu = "${compiler}/bin/${compiler.targetPrefix}c++";
      AR_x86_64_pc_windows_gnu = "${compiler.bintools}/bin/${compiler.targetPrefix}ar";
      BINDGEN_EXTRA_CLANG_ARGS_x86_64_pc_windows_gnu = "-isystem ${lib.getDev mingw.stdenv.cc.libc}/include";
      NIX_LDFLAGS_x86_64_w64_mingw32 = "-L${mingw.windows.pthreads}/lib";
    };
    buildTools = [compiler pkgs.cmake pkgs.rustPlatform.bindgenHook];
    arguments =
      environment
      // {
        inherit (config.rust-project) src;
        pname = "office-windows";
        version = config.rust-project.cargoToml.workspace.package.version;
        # The second one has the program that the browsers start.
        cargoExtraArgs = "-p office-app -p office-mcp";
        strictDeps = true;
        # The dev shell has the tests: they need Wine.
        doCheck = false;
        nativeBuildInputs = buildTools;
        dontUseCmakeConfigure = true;
        extraDummyScript = keepRaylib;
      };
    program = craneLib.buildPackage (arguments
      // {
        cargoArtifacts = craneLib.buildDepsOnly arguments;
        stripAllList = [];
        postInstall = "${compiler.targetPrefix}strip $out/bin/*.exe";
      });
    # Each DLL must be a part of Windows. The archive has no others.
    systemLibraries = [
      "advapi32"
      "bcrypt"
      "bcryptprimitives"
      "crypt32"
      "dbghelp"
      "gdi32"
      "kernel32"
      "ktmw32"
      "msvcrt"
      "ncrypt"
      "ntdll"
      "ole32"
      "oleaut32"
      "secur32"
      "shell32"
      "user32"
      "userenv"
      "winmm"
      "ws2_32"
    ];
  in
    lib.mkIf (system == "x86_64-linux") {
      packages.windows = pkgs.runCommand "Office-Windows-x86_64.zip" {nativeBuildInputs = [compiler.bintools pkgs.zip];} ''
        mkdir -p Office/bin Office/share/office Office/licenses
        cp ${program}/bin/{office,clanker-office-design-host}.exe Office/bin/
        cp -r --no-preserve=mode ${../assets} Office/share/office/assets
        cp -r --no-preserve=mode ${../extension} Office/share/office/extension

        for program in Office/bin/*.exe; do
          # Windows opens a terminal for other programs.
          # Read the complete output first: grep closes a pipe at the first match, and objdump then fails.
          headers=$(${compiler.targetPrefix}objdump -p "$program")
          grep -q 'Subsystem.*(Windows GUI)' <<< "$headers"
        done
        for library in $(${compiler.targetPrefix}objdump -p Office/bin/*.exe | sed -n 's/.*DLL Name: //p' | tr A-Z a-z | sort -u); do
          case " ${lib.concatStringsSep " " systemLibraries} " in
            *" ''${library%.dll} "*) ;;
            *) case $library in
              api-ms-win-*) ;;
              *) echo "Windows does not have the library $library."; exit 1 ;;
            esac ;;
          esac
        done

        for crate in ${craneLib.vendorCargoDeps {src = ../.;}}/*/*/ ${../third_party}/raylib-sys/; do
          name=$(basename "$crate")
          for file in "$crate"LICEN[CS]E* "$crate"COPYING* "$crate"raylib/LICENSE*; do
            test -f "$file" || continue
            mkdir -p "Office/licenses/$name"
            cp --no-preserve=mode "$file" "Office/licenses/$name/"
          done
        done
        # The program has parts of the C runtime and of the thread library of MinGW.
        mkdir "$TMPDIR/mingw" Office/licenses/{mingw-w64-runtime,winpthreads}
        tar -xf ${mingw.windows.mingw_w64.src} -C "$TMPDIR/mingw" --strip-components=1 --wildcards '*/COPYING*'
        cp "$TMPDIR/mingw/COPYING.MinGW-w64-runtime/COPYING.MinGW-w64-runtime.txt" Office/licenses/mingw-w64-runtime/
        cp "$TMPDIR/mingw/mingw-w64-libraries/winpthreads/COPYING" Office/licenses/winpthreads/

        test -f Office/licenses/raylib-sys/LICENSE

        find Office -exec touch --date=@$SOURCE_DATE_EPOCH {} +
        find Office -type f | LC_ALL=C sort | TZ=UTC zip -X -q -9 "$TMPDIR/office.zip" -@
        cp "$TMPDIR/office.zip" $out
      '';

      devShells.windows = pkgs.mkShell (environment
        // {
          packages = buildTools ++ [toolchain pkgs.wineWow64Packages.stable pkgs.python3 pkgs.xorg-server pkgs.xdotool pkgs.imagemagick];
          LD_LIBRARY_PATH = lib.makeLibraryPath [pkgs.mesa pkgs.libGL];
          LIBGL_DRIVERS_PATH = "${lib.getLib pkgs.mesa}/lib/dri";
          __GLX_VENDOR_LIBRARY_NAME = "mesa";
        });
    };
}
