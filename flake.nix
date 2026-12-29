{
  description = "Clanker Office: a GUI app for visualizing agent teams";

  inputs = {
    # The C reference renders its fonts with the Raylib of this revision.
    nixpkgs.url = "github:nixos/nixpkgs/23bf3288d87fd6d46b0f2ef6e7050b770839f5d6";
    # Update the CLIs of Codex and Copilot with `nix flake update nixpkgs-clis`.
    nixpkgs-clis.url = "github:nixos/nixpkgs/nixos-unstable";
    flake-parts.url = "github:hercules-ci/flake-parts";
    rust-flake = {
      url = "github:juspay/rust-flake";
      inputs.nixpkgs.follows = "nixpkgs";
      inputs.rust-overlay.url = "github:oxalica/rust-overlay";
    };
    nix-appimage = {
      url = "github:ralismark/nix-appimage";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = inputs @ {flake-parts, ...}:
    flake-parts.lib.mkFlake {inherit inputs;} {
      systems = ["x86_64-linux" "aarch64-linux"];

      imports = [
        inputs.rust-flake.flakeModules.default
        inputs.rust-flake.flakeModules.nixpkgs
        ./nix/appimage.nix
        ./nix/clis.nix
        ./nix/raylib.nix
        ./nix/windows.nix
      ];

      perSystem = {
        config,
        self',
        pkgs,
        lib,
        keepRaylib,
        ...
      }: let
        libraryCrate = {autoWire = ["clippy"];};
        # The raylib crate builds the C sources in third_party and generates its bindings.
        raylibBuildTools = [pkgs.cmake pkgs.rustPlatform.bindgenHook];
        raylibLibraries = with pkgs; [libGL libx11 libxcursor libxext libxi libxinerama libxrandr];
        # GLFW and miniaudio open these at run time.
        runtimeLibraries = raylibLibraries ++ [pkgs.alsa-lib pkgs.libpulseaudio];
        ciTools = [pkgs.python3 pkgs.ffmpeg-headless pkgs.nodejs-slim pkgs.xdotool pkgs.xorg-server pkgs.openbox pkgs.xclip pkgs.imagemagick pkgs.shared-mime-info];
      in {
        rust-project.crates = {
          office-core = libraryCrate;
          office-harnesses = libraryCrate;
          office-machines = libraryCrate;
          office-mcp = libraryCrate;
          office-engine = libraryCrate;
          office-sim = libraryCrate;
          office-app = {
            autoWire = ["clippy"];
            crane = {
              args = {
                nativeBuildInputs = raylibBuildTools;
                buildInputs = raylibLibraries;
                dontUseCmakeConfigure = true;
                extraDummyScript = keepRaylib;
              };
              extraBuildArgs = {
                # The package also has the program that the browsers start.
                cargoExtraArgs = "-p office-app -p office-mcp";
                # The tests start real processes and an X server. Run them with the ci shell.
                doCheck = false;
                postInstall = ''
                  mkdir -p $out/share/office
                  cp -r --no-preserve=mode ${./assets} $out/share/office/assets
                  cp -r --no-preserve=mode ${./extension} $out/share/office/extension
                '';
                postFixup = ''
                  patchelf --add-rpath ${lib.makeLibraryPath runtimeLibraries} $out/bin/office
                '';
                meta.mainProgram = "office";
              };
            };
          };
        };

        packages = let
          office = config.rust-project.crates.office-app.crane.outputs.drv.crate;
        in {
          # Without the CLIs. `default` is in nix/clis.nix.
          inherit office;
        };

        devShells = {
          default = pkgs.mkShell {
            inputsFrom = [self'.devShells.rust];
            packages = ciTools ++ raylibBuildTools ++ raylibLibraries;
            LD_LIBRARY_PATH = lib.makeLibraryPath runtimeLibraries;
          };
          # A runner without a GPU uses the software renderer of Mesa.
          ci = pkgs.mkShell {
            inputsFrom = [self'.devShells.rust];
            packages = ciTools ++ raylibBuildTools ++ raylibLibraries;
            LD_LIBRARY_PATH = lib.makeLibraryPath ([pkgs.mesa] ++ runtimeLibraries);
            LIBGL_DRIVERS_PATH = "${lib.getLib pkgs.mesa}/lib/dri";
            __GLX_VENDOR_LIBRARY_NAME = "mesa";
          };
        };
      };
    };
}
