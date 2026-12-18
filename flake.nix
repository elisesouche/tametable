{
  description = "Tametable: prep RPG campaigns from plain-text vaults";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs = { self, nixpkgs, flake-utils }:
    flake-utils.lib.eachDefaultSystem (system:
      let
        pkgs = import nixpkgs { inherit system; };
        # What the desktop app (Tauri, crates/tametable-desktop) links against.
        desktopLibs = with pkgs; [
          webkitgtk_4_1 gtk3 libsoup_3 glib cairo pango gdk-pixbuf atk
          librsvg openssl glib-networking
        ];
      in {
        devShells.default = pkgs.mkShell {
          packages = with pkgs; [
            cargo rustc rustfmt clippy rust-analyzer
            nodejs_22 pnpm
            pandoc poppler-utils
            (tesseract.override { enableLanguages = [ "fra" "eng" ]; })
            just pkg-config wrapGAppsHook3 xdg-utils
          ] ++ desktopLibs;
          RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
          shellHook = ''
            export LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath desktopLibs}:$LD_LIBRARY_PATH"
            export GIO_MODULE_DIR="${pkgs.glib-networking}/lib/gio/modules"
            export XDG_DATA_DIRS="${pkgs.gsettings-desktop-schemas}/share/gsettings-schemas/${pkgs.gsettings-desktop-schemas.name}:${pkgs.gtk3}/share/gsettings-schemas/${pkgs.gtk3.name}:$XDG_DATA_DIRS"
          '';
        };
      });
}
