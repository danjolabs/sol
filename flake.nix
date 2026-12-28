{
  description = "Sol's development shell for Linux";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { nixpkgs, ... }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forEachSystem = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      # Everything but the Rust toolchain, which is rustup's.
      devShells = forEachSystem (
        pkgs:
        let
          libraries = with pkgs; [
            alsa-lib
            atk
            cairo
            fontconfig
            freetype
            gdk-pixbuf
            glib
            gtk3
            harfbuzz
            libsoup_3
            libx11
            libxcb
            libxcursor
            libxi
            libxkbcommon
            libxrandr
            openssl
            pango
            stdenv.cc.cc.lib
            vulkan-loader
            wayland
            webkitgtk_4_1
            zlib
          ];
          target = pkgs.stdenv.hostPlatform.rust.cargoEnvVarTarget;
        in
        {
          default = pkgs.mkShell {
            nativeBuildInputs = with pkgs; [
              cmake
              pkg-config
            ];
            buildInputs = libraries;

            # rustup's linker doesn't record where Nix keeps the libraries.
            # Recorded in the exe rather than set in LD_LIBRARY_PATH, so that Sol
            # also starts outside this shell and other programs in it are left alone.
            "CARGO_TARGET_${target}_RUSTFLAGS" =
              "-C link-arg=-Wl,-rpath,${pkgs.lib.makeLibraryPath libraries}";
          };
        }
      );
    };
}
