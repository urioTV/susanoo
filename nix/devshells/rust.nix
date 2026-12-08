# Rust profile: the toolchain from rust-toolchain.toml (with Android targets)
# plus quality and linking tools.
#
# Exposes:
#   _module.args.rustDev  — pieces reused by default.nix / ci.nix
#   devshells.rust        — standalone `nix develop .#rust` profile
{...}: {
  perSystem = {
    pkgs,
    lib,
    ...
  }: let
    rustToolchain = pkgs.rust-bin.fromRustupToolchainFile ../../rust-toolchain.toml;

    # General MIDI bank for MIDI playback: loaded by the desktop build through
    # SUSANOO_SOUNDFONT and packed into the APK by android/compose/build-apk.sh.
    # not code — the licence is in
    # crates/susanoo-app/assets/soundfonts/LICENSE-GeneralUser-GS.txt.
    soundfont = pkgs.soundfont-generaluser-gs;

    rustPackages = with pkgs;
      [
        rustToolchain
        # C linker for -sys crates and build scripts.
        stdenv.cc
        cargo-nextest
        cargo-deny
        cargo-audit
        # Linking and headers for -sys crates (openssl, sqlite, ...).
        pkg-config
        openssl
        sqlite
        soundfont
      ]
      # `cmake` is sometimes needed by -sys crates; Linux only.
      ++ lib.optionals pkgs.stdenv.hostPlatform.isLinux [cmake]
      # cpal's ALSA backend (the desktop sound card) links libasound through
      # alsa-sys, which finds it with pkg-config.
      ++ lib.optionals pkgs.stdenv.hostPlatform.isLinux [alsa-lib];

    rustEnv = [
      {
        name = "RUST_BACKTRACE";
        value = "1";
      }
      {
        name = "CARGO_TERM_COLOR";
        value = "always";
      }
      # External -sys crates must link against the devshell openssl.
      {
        name = "OPENSSL_DIR";
        eval = "${pkgs.openssl.dev}";
      }
      # The bundled SoundFont: the desktop build finds it here (at run time,
      # and baked in at build time) and android/compose/build-apk.sh packs it.
      {
        name = "SUSANOO_SOUNDFONT";
        eval = "${soundfont}/share/soundfonts/GeneralUser-GS.sf2";
      }
      # crates/susanoo-ruby: rb-sys runs bindgen over the engine's Ruby
      # headers (libclang, with the C library's headers found the way the
      # clang wrapper finds them) and reads RbConfig from the same Ruby the
      # engine embeds, built by runtime/ruby-host/build.sh. Android builds
      # point RUBY at that target's rbconfig (android/compose/build-apk.sh).
      {
        name = "LIBCLANG_PATH";
        eval = "${pkgs.llvmPackages.libclang.lib}/lib";
      }
      {
        name = "BINDGEN_EXTRA_CLANG_ARGS_x86_64_unknown_linux_gnu";
        # `-nostdinc`: only these headers. On a non-NixOS host (CI's Ubuntu
        # runner) libclang would otherwise add `/usr/include`, whose glibc
        # does not match the Nix one and breaks the Ruby headers. Scoped to the
        # host target: Android builds keep the NDK's sysroot.
        eval = "\"-nostdinc -isystem ${pkgs.llvmPackages.libclang.lib}/lib/clang/${lib.versions.major pkgs.llvmPackages.libclang.version}/include -isystem ${lib.getDev pkgs.stdenv.cc.libc}/include\"";
      }
      {
        name = "RUBY";
        eval = "$PRJ_ROOT/runtime/ruby-host/install/bin/ruby";
      }
      # The tests start a Ruby VM: libruby from the same build.
      {
        name = "LD_LIBRARY_PATH";
        eval = "$PRJ_ROOT/runtime/ruby-host/install/lib\${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}";
      }
    ];

    rustStartup = ''
      if [ -z "''${RUST_DEVSHELL_INITIALIZED:-}" ]; then
        RUST_DEVSHELL_INITIALIZED=1

        # alsa-sys asks pkg-config for alsa; the dev output's .pc files are
        # not on the default path.
        export PKG_CONFIG_PATH="${pkgs.lib.makeSearchPathOutput "dev" "lib/pkgconfig" [pkgs.alsa-lib]}''${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"

        if ! command -v rustc >/dev/null 2>&1; then
          echo "rust: no rustc in PATH - check rust-toolchain.toml" >&2
        else
          echo "rust: $(rustc --version)"

          # Verify the Android targets from rust-toolchain.toml.
          sysroot="$(rustc --print sysroot)"
          for t in aarch64-linux-android x86_64-linux-android; do
            if [ -d "$sysroot/lib/rustlib/$t" ]; then
              echo "  target ok: $t"
            else
              echo "  target MISSING: $t (rustup target add $t)" >&2
            fi
          done
        fi
      fi
    '';

    rustCommands = [
      {
        name = "rs-fmt";
        category = "rust";
        help = "Format the whole workspace (cargo fmt)";
        command = "cd \"$PRJ_ROOT\" && cargo fmt --all";
      }
      {
        name = "rs-fmt-check";
        category = "rust";
        help = "Check formatting without writing (for CI)";
        command = "cd \"$PRJ_ROOT\" && cargo fmt --all -- --check";
      }
      {
        name = "rs-lint";
        category = "rust";
        help = "Clippy on all targets, warnings as errors";
        command = "cd \"$PRJ_ROOT\" && cargo clippy --workspace --all-targets -- -D warnings";
      }
      {
        name = "rs-test";
        category = "rust";
        help = "Workspace tests (nextest)";
        command = "cd \"$PRJ_ROOT\" && cargo nextest run --workspace";
      }
      {
        name = "rs-test-gpu";
        category = "rust";
        help = "Renderer tests on the GPU (Vulkan loader from the host)";
        # wgpu's Vulkan backend dlopens libvulkan.so.1, which lives in the
        # host's driver directory on NixOS rather than in the devshell.
        command = "cd \"$PRJ_ROOT\" && LD_LIBRARY_PATH=/run/opengl-driver/lib cargo nextest run -p susanoo-render";
      }
      {
        name = "rs-doc";
        category = "rust";
        help = "Workspace docs with warnings as errors";
        command = "cd \"$PRJ_ROOT\" && RUSTDOCFLAGS=\"-D warnings\" cargo doc --workspace --no-deps";
      }
      {
        name = "rs-deny";
        category = "rust";
        help = "Licence and advisory audit (cargo-deny)";
        command = "cd \"$PRJ_ROOT\" && cargo deny check";
      }
    ];

    rustDev = {
      inherit rustPackages rustCommands rustEnv rustStartup;
      inherit rustToolchain;
    };

    motd = profile: ''
      {202}Susanoo{reset} — open RPG Maker XP/VX/VX Ace launcher
      Profile: ${profile}
      Project root: $PRJ_ROOT

      $(type -p menu &>/dev/null && menu)
    '';
  in {
    _module.args = {inherit rustDev;};

    devshells.rust = {
      devshell = {
        name = "susanoo-rust";
        motd = motd "rust";
        startup.load-rust-env.text = rustStartup;
      };
      env = rustEnv;
      packages = rustPackages;
      commands = rustCommands;
    };
  };
}
