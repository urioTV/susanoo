# Ruby profile: everything needed to build the CRuby fork Susanoo embeds.
#
# The engine and its Ruby VM are Rust now. The one external dependency in C is
# mkxp-z's Ruby 3.1 fork (`runtime/ruby-android`), built for the desktop by
# `runtime/ruby-host/build.sh` and cross-built for Android by
# `runtime/ruby-android/build.sh`. Both are out-of-tree builds driven by
# autotools; nothing here runs meson or builds C++.
#
# Exposes:
#   _module.args.engineDev — pieces reused by default.nix
#   devshells.engine       — standalone `nix develop .#engine` profile
{...}: {
  perSystem = {
    pkgs,
    lib,
    ...
  }: let
    rubyPackages = with pkgs;
      [
        stdenv.cc
        gnumake
        pkg-config
        # autotools, needed to (re)generate Ruby's configure and Makefile
        autoconf
        gettext
        automake
        libtool
        m4
        perl
        patch
        # Core: zlib and the Ruby extension headers are still linked.
        zlib
        zlib.dev
        libyaml
        libffi
        # A fresh checkout has no generated sources; Ruby's build needs a host
        # ruby ("baseruby") to make them. Any 3.x works.
        ruby
        bison
        # Tooling
        git
        which
      ]
      ++ lib.optionals pkgs.stdenv.hostPlatform.isLinux [patchelf];

    engineEnv = [
      {
        # devshell does not expose `dev` outputs to pkg-config by itself.
        name = "PKG_CONFIG_PATH";
        eval = "${pkgs.lib.makeSearchPathOutput "dev" "lib/pkgconfig" rubyPackages}:${pkgs.lib.makeSearchPathOutput "dev" "share/pkgconfig" rubyPackages}";
      }
      {
        # libiconv's configure.ac needs gettext's m4 macros (AM_ICONV,
        # AM_LANGINFO_CODESET) when regenerating with autoreconf.
        name = "ACLOCAL_PATH";
        eval = "${pkgs.gettext}/share/aclocal";
      }
    ];

    engineStartup = ''
      if [ -z "''${RUBY_DEVSHELL_INITIALIZED:-}" ]; then
        RUBY_DEVSHELL_INITIALIZED=1

        if command -v autoconf >/dev/null 2>&1; then
          echo "ruby: $(autoconf --version | head -1)"
        else
          echo "ruby: no autoconf - Ruby cannot be configured" >&2
        fi

        if [ -f "$PRJ_ROOT/runtime/ruby-host/install/bin/ruby" ]; then
          echo "ruby: desktop build present"
        else
          echo "ruby: desktop build missing - run runtime/ruby-host/build.sh all" >&2
        fi
      fi
    '';

    engineCommands = [
      {
        name = "ruby-host-build";
        category = "ruby";
        help = "Build the desktop Ruby (mkxp-z 3.1 fork, static extensions)";
        command = "cd \"$PRJ_ROOT\" && ./runtime/ruby-host/build.sh all";
      }
      {
        name = "ruby-android-build";
        category = "ruby";
        help = "Cross-build Ruby for Android (ABI=arm64-v8a|x86_64)";
        command = "cd \"$PRJ_ROOT\" && ./runtime/ruby-android/build.sh all";
      }
      {
        name = "ruby-clean";
        category = "ruby";
        help = "Remove the desktop Ruby build directory";
        command = "rm -rf \"$PRJ_ROOT/runtime/ruby-host/build\"";
      }
    ];

    engineDev = {
      # Kept under the aggregate's name: default.nix merges this profile.
      enginePackages = rubyPackages;
      inherit engineCommands engineEnv engineStartup;
    };

    motd = profile: ''
      {202}Susanoo{reset} — open RPG Maker XP/VX/VX Ace launcher
      Profile: ${profile}
      Project root: $PRJ_ROOT

      $(type -p menu &>/dev/null && menu)
    '';
  in {
    _module.args = {inherit engineDev;};

    devshells.engine = {
      devshell = {
        name = "susanoo-ruby";
        motd = motd "ruby (CRuby fork)";
        startup.load-engine-env.text = engineStartup;
      };
      env = engineEnv;
      packages = rubyPackages;
      commands = engineCommands;
    };
  };
}
