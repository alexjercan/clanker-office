# One file for other Linux systems. It has all libraries, and Mesa to draw without a graphics driver.
{inputs, ...}: {
  perSystem = {
    self',
    pkgs,
    lib,
    system,
    ...
  }: let
    # Only OpenGL for X11. The full package also has Vulkan, and Python for its tools.
    mesa = pkgs.runCommand "mesa-window" {nativeBuildInputs = [pkgs.patchelf pkgs.removeReferencesTo];} ''
      mkdir -p $out/lib
      cp -P ${lib.getLib pkgs.mesa}/lib/{libGLX_mesa,libgallium}* $out/lib/
      chmod -R u+w $out
      for library in $(find $out/lib -type f); do
        patchelf --add-rpath $out/lib "$library"
        remove-references-to -t ${lib.getLib pkgs.mesa} "$library"
      done
    '';
    # Only the window needs these. The app keeps them away from the programs that it starts.
    variables = {
      LIBGL_ALWAYS_SOFTWARE = "1";
      __GLX_VENDOR_LIBRARY_NAME = "mesa";
    };
    portable = pkgs.runCommand "office-portable" {nativeBuildInputs = [pkgs.makeWrapper pkgs.patchelf];} ''
      cp -r --no-preserve=ownership ${self'.packages.office} $out
      chmod -R u+w $out
      # The dispatch library finds the driver only if the program already has it.
      patchelf --add-needed libGLX_mesa.so.0 --add-rpath ${mesa}/lib $out/bin/office
      wrapProgram $out/bin/office \
        ${lib.concatStringsSep " " (lib.mapAttrsToList (name: value: "--set ${name} ${value}") variables)} \
        --set OFFICE_WINDOW_VARIABLES ${lib.concatStringsSep ":" (lib.attrNames variables)}
    '';
    # Without FUSE, the runtime unpacks all files and removes them at the end. With musl, `nftw` does nothing
    # if it can open zero folders, so the files stay.
    runtime = inputs.nix-appimage.appimage-runtimes.${system}.appimage-type2-runtime.overrideAttrs {
      postPatch = ''
        substituteInPlace src/runtime/runtime.c \
          --replace-fail '&rm_recursive_callback, 0,' '&rm_recursive_callback, 16,'
      '';
    };
  in
    lib.mkIf (system == "x86_64-linux") {
      packages.appimage = inputs.nix-appimage.lib.${system}.mkAppImage {
        name = "Office-x86_64.AppImage";
        program = "${portable}/bin/office";
        inherit runtime;
      };
    };
}
