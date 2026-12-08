# Helper packages unrelated to Rust or Android: shell tooling, Nix
# formatting, diagnostics.
{...}: {
  perSystem = {
    pkgs,
    lib,
    ...
  }: let
    toolsPackages = with pkgs;
      [
        git
        git-lfs
        jq
        yq-go
        curl
        wget
        ripgrep
        fd
        tree
        hyperfine
        just
        # Nix and TOML formatting/linting.
        # `statix` is deliberately absent: its W10 (empty module pattern) and
        # W20 (repeated keys in `devshell.startup.<id>.text`) rules conflict
        # with idiomatic Nix module style and numtide/devshell.
        alejandra
        nixfmt
        deadnix
        taplo
        # Binary and .so debugging
        binutils
        file
        patchelf
      ]
      # Libraries required just to open an egui/glutin window
      # (winit dlopens libwayland-client).
      ++ guiLibs
      ++ lib.optionals pkgs.stdenv.hostPlatform.isLinux [ltrace strace];

    # GUI libraries: the devshell does not set LD_LIBRARY_PATH by itself,
    # and winit/glutin load these at runtime through dlopen.
    guiLibs = with pkgs; [
      wayland
      libglvnd
      libxkbcommon
      libx11
      libxcursor
      libxi
      libxrandr
    ];

    toolsEnv = [
      {
        name = "PROJECT_NAME";
        value = "susanoo";
      }
      {
        name = "LD_LIBRARY_PATH";
        eval = "${pkgs.lib.makeLibraryPath guiLibs}";
      }
    ];

    toolsStartup = ''
      if [ -z "''${TOOLS_DEVSHELL_INITIALIZED:-}" ]; then
        TOOLS_DEVSHELL_INITIALIZED=1

        if [ -f "$PRJ_ROOT/flake.nix" ]; then
          echo "nix: flake.nix present - run 'nix flake check --no-build' before committing"
        fi
      fi
    '';

    toolsCommands = [
      {
        name = "fmt-nix";
        category = "nix";
        help = "Format all Nix files (alejandra)";
        command = "cd \"$PRJ_ROOT\" && alejandra .";
      }
      {
        name = "lint-nix";
        category = "nix";
        help = "alejandra --check + deadnix (statix skipped on purpose, see above)";
        command = "cd \"$PRJ_ROOT\" && alejandra --check . && deadnix --fail .";
      }
      {
        name = "fmt-all";
        category = "nix";
        help = "Format Nix, Rust and TOML in one go";
        command = "cd \"$PRJ_ROOT\" && alejandra . && cargo fmt --all && taplo fmt";
      }
      {
        name = "check";
        category = "nix";
        help = "Full local check: flake + fmt + clippy + tests";
        command = ''
          cd "$PRJ_ROOT" || exit 1
          nix flake check --no-build || exit 1
          alejandra --check . || exit 1
          cargo fmt --all -- --check || exit 1
          cargo clippy --workspace --all-targets -- -D warnings || exit 1
          cargo nextest run --workspace || exit 1
        '';
      }
    ];

    toolsDev = {
      inherit toolsPackages toolsCommands toolsEnv toolsStartup;
    };

    motd = profile: ''
      {202}Susanoo{reset} — open RPG Maker XP/VX/VX Ace launcher
      Profile: ${profile}
      Project root: $PRJ_ROOT

      $(type -p menu &>/dev/null && menu)
    '';
  in {
    _module.args = {inherit toolsDev;};

    devshells.tools = {
      devshell = {
        name = "susanoo-tools";
        motd = motd "tools";
        startup.load-tools-env.text = toolsStartup;
      };
      env = toolsEnv;
      packages = toolsPackages;
      commands = toolsCommands;
    };
  };
}
