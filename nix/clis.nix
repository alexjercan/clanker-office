# `nix run .` also has the CLIs of Codex and Copilot. An own installation of the user on PATH comes first.
{inputs, ...}: {
  perSystem = {
    self',
    pkgs,
    lib,
    system,
    ...
  }: let
    # The CLIs change each week, and the nixpkgs of the app stays the same for its fonts.
    source = import inputs.nixpkgs-clis {
      inherit system;
      config.allowUnfreePredicate = package: lib.getName package == "github-copilot-cli";
    };
    clis = {
      inherit (source) codex;
      copilot = source.github-copilot-cli;
    };
  in {
    packages =
      clis
      // {
        default = pkgs.symlinkJoin {
          name = "office-with-clis";
          paths = [self'.packages.office];
          nativeBuildInputs = [pkgs.makeWrapper];
          postBuild = ''
            wrapProgram $out/bin/office --suffix PATH : ${lib.makeBinPath (lib.attrValues clis)}
          '';
          meta.mainProgram = "office";
        };
      };
  };
}
