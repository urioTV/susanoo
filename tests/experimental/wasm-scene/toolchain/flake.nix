{
  description = "Throwaway toolchain for the wasm32 scene probe (not committed)";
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
    rust = pkgs.rust-bin.fromRustupToolchain {
      channel = "1.99.1";
      components = ["rustfmt" "clippy"];
      targets = ["wasm32-unknown-unknown" "x86_64-unknown-linux-gnu"];
    };
  in {
    devShells.${system}.default = pkgs.mkShell {
      packages = [rust pkgs.nodejs_22 pkgs.stdenv.cc];
    };
  };
}
