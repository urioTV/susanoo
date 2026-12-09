{
  description = "Throwaway toolchain for the wasm32-wasip1 guest probe (see ../README.md)";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = {
    nixpkgs,
    rust-overlay,
    ...
  }: let
    system = "x86_64-linux";
    pkgs = import nixpkgs {
      inherit system;
      overlays = [rust-overlay.overlays.default];
    };

    # Same Rust as the repository (rust-toolchain.toml) plus the WASI target.
    # The repository's own toolchain deliberately does not carry it: this
    # probe's build path must not change what every other build downloads.
    rust = pkgs.rust-bin.fromRustupToolchain {
      channel = "1.99.1";
      components = ["rustfmt" "clippy"];
      targets = ["wasm32-wasip1" "x86_64-unknown-linux-gnu"];
    };
  in {
    devShells.${system}.default = pkgs.mkShell {
      packages = [
        rust
        # The host binary and rb-sys's build scripts are native.
        pkgs.stdenv.cc
        # `wasm-opt --asyncify`: CRuby's wasm port needs Asyncify to implement
        # setjmp/longjmp (`ruby/wasm/setjmp.c`).
        pkgs.binaryen
        # Downloads the pinned WASI sysroot and wasi-sdk tarballs.
        pkgs.curl
        pkgs.gnutar
        pkgs.gzip
        # wasm object inspection in the probe's own checks.
        pkgs.llvm
        pkgs.wasm-tools
        # rb-sys runs bindgen over the WASI Ruby headers; libclang parses them
        # with the wasm sysroot this probe passes in `BINDGEN_EXTRA_CLANG_ARGS`.
        pkgs.llvmPackages.libclang.lib
      ];

      shellHook = ''
        export LIBCLANG_PATH="${pkgs.llvmPackages.libclang.lib}/lib"
      '';
    };
  };
}
