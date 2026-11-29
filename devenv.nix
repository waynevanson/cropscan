{ pkgs, ... }:

let
  runtimeLibs = [
    pkgs.wayland
    pkgs.libxkbcommon
    pkgs.fontconfig
    pkgs.freetype
    pkgs.vulkan-loader
    pkgs.mesa
    pkgs.openssl
    pkgs.zlib
    pkgs.libx11
    pkgs.libxcursor
    pkgs.libxrandr
    pkgs.libxi
    pkgs.libxcb
  ];
in
{
  languages.rust = {
    enable = true;
    channel = "stable";
    # GPUI's development branch currently targets this toolchain.
    version = "1.100.0";
    components = [
      "rustc"
      "cargo"
      "rust-src"
      "rustfmt"
      "clippy"
      "rust-analyzer"
    ];
  };

  packages = with pkgs; [
    # Rust build/tooling
    pkg-config
    openssl
    zlib

    # GPUI Linux windowing / rendering
    fontconfig
    freetype
    wayland
    wayland-protocols
    libxkbcommon
    vulkan-loader
    vulkan-headers
    mesa

    # X11 fallback
    libx11
    libxcursor
    libxrandr
    libxi
    libxcb

    # Useful while developing
    bacon
    direnv
  ];

  env = {
    RUST_BACKTRACE = "1";
    # GPUI loads Wayland/X11/xkbcommon dynamically, and wgpu loads Vulkan at
    # runtime. Keep them on the loader path inside `nix develop` and direnv.
    LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath runtimeLibs;
  };

  enterShell = ''
    echo "CropScan development environment"
    echo "  cargo run --release -- ~/Pictures/p3.pdf"
    echo "  bacon"
    echo "  bacon clippy"
    echo "  bacon test"
    echo "  bacon fmt"
    echo "  bacon run -- ~/Pictures/p3.pdf"
  '';
}
