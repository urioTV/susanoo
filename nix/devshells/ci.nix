# Minimal subset for CI.
#
# Deliberately NOT included:
#   - Android SDK/NDK/JDK/Gradle (`androidDev`) — CI builds host crates only;
#     APK assembly has its own job with a dedicated image,
#   - Nix linters (alejandra/deadnix) and diagnostic tools
#     (binutils, strace, hyperfine) — those are developer tools,
#   - cargo-audit (slow, has its own job),
#   - cargo-ndk.
#
# Keeps the same Rust `env` and the same startup hook, because CI needs the
# same variables (RUST_BACKTRACE, OPENSSL_DIR).
{...}: {
  perSystem = {
    pkgs,
    rustDev,
    ...
  }: let
    ciPackages = with pkgs; [
      rustDev.rustToolchain
      stdenv.cc
      cargo-nextest
      cargo-deny
      git
      jq
      pkg-config
      openssl
      sqlite
    ];

    motd = profile: ''
      {202}Susanoo{reset} — CI
      Profile: ${profile}
      Project root: $PRJ_ROOT

      $(type -p menu &>/dev/null && menu)
    '';
  in {
    devshells.ci = {
      devshell = {
        name = "susanoo-ci";
        motd = motd "ci (rust minimal)";
        startup.load-rust-env.text = rustDev.rustStartup;
      };
      env = rustDev.rustEnv;
      packages = ciPackages;
      # Only the commands CI actually calls.
      commands = rustDev.rustCommands;
    };
  };
}
