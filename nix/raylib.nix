# The altered copy of the crate raylib-sys in `third_party`. The check proves that it is the crate from
# crates.io without some files, plus our patch.
{self, ...}: {
  perSystem = {
    config,
    pkgs,
    lib,
    ...
  }: let
    copy = ../third_party/raylib-sys;
    changes = ../third_party/raylib-sys.patch;
    original = pkgs.fetchurl {
      name = "raylib-sys-6.0.0.tar.gz";
      url = "https://static.crates.io/crates/raylib-sys/raylib-sys-6.0.0.crate";
      sha256 = "36be0f95d9ea818847eedf4a6a73cbd5331db5a558069747dae827ac3c12fdf8";
    };
    # The build does not read these. CMake needs the README. The tests stay, because `Cargo.toml` names them.
    leftOut = [
      ".cargo_vcs_info.json"
      "Cargo.lock"
      "Cargo.toml.orig"
      "GENERATING_BINDINGS.md"
      "binding/.gitattributes"
      "raygui-examples"
      "raylib/.github"
      "raylib/.gitignore"
      "raylib/BINDINGS.md"
      "raylib/CHANGELOG"
      "raylib/CONTRIBUTING.md"
      "raylib/CONVENTIONS.md"
      "raylib/FAQ.md"
      "raylib/HISTORY.md"
      "raylib/ROADMAP.md"
      "raylib/SECURITY.md"
      "raylib/build.zig"
      "raylib/build.zig.zon"
      "raylib/logo"
      "raylib/tools"
      "raylib/src/external/RGFW"
      "raylib/src/external/glfw/.mailmap"
      "raylib/src/external/glfw/CONTRIBUTORS.md"
      "raylib/src/external/glfw/README.md"
    ];
    unaltered = pkgs.runCommand "raylib-sys-unaltered" {} ''
      mkdir $out
      tar -xzf ${original} -C $out --strip-components=1
      cd $out
      for name in ${toString leftOut}; do
        # A name that is not there is a fault in the list.
        test -e "$name"
        rm -r "$name"
      done
    '';
    expected = pkgs.runCommand "raylib-sys-altered" {} ''
      cp -r --no-preserve=mode ${unaltered} $out
      cd $out
      patch -p1 --no-backup-if-mismatch < ${changes}
    '';
  in {
    rust-project.src = lib.cleanSourceWith {
      src = self;
      # The copy has C sources too.
      filter = path: type:
        lib.hasInfix "/third_party/" path || config.rust-project.crane-lib.filterCargoSources path type;
    };
    # crane builds the dependencies first, and replaces the sources of local crates. This one is a dependency.
    _module.args.keepRaylib = ''
      rm -r $out/third_party/raylib-sys
      cp -r --no-preserve=mode ${copy} $out/third_party/raylib-sys
    '';

    checks.raylib-sys =
      pkgs.runCommand "raylib-sys-check" {passthru = {inherit unaltered;};}
      "diff -r ${expected} ${copy} && touch $out";
  };
}
