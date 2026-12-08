{
  description = "Susanoo — open source RPG Maker XP/VX/VX Ace player and launcher (Rust + egui)";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    flake-parts.url = "github:hercules-ci/flake-parts";
    devshell.url = "github:numtide/devshell";

    # Why an extra input: nixpkgs does not ship rust-std for Android targets.
    # rust-overlay provides a hermetic toolchain with `targets = [...]` read
    # from rust-toolchain.toml.
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = inputs @ {
    flake-parts,
    devshell,
    ...
  }:
    flake-parts.lib.mkFlake {inherit inputs;} {
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "x86_64-darwin"
        "aarch64-darwin"
      ];

      perSystem = {system, ...}: {
        _module.args.pkgs = import inputs.nixpkgs {
          inherit system;
          overlays = [inputs.rust-overlay.overlays.default];
          config = {
            # Android SDK/NDK in nixpkgs are marked unfree.
            allowUnfree = true;

            # LEGAL NOTE: this flag accepts Google's Android SDK licence
            # on your behalf (config.android_sdk.accept_license).
            # Remove it if you do not accept it - then only the
            # profiles without Android remain usable.
            android_sdk.accept_license = true;
          };
        };
      };

      imports = [
        devshell.flakeModule
        ./nix/devshells/rust.nix
        ./nix/devshells/android.nix
        ./nix/devshells/emulator.nix
        ./nix/devshells/engine.nix
        ./nix/devshells/tools.nix
        ./nix/devshells/default.nix
        ./nix/devshells/ci.nix
      ];
    };
}
