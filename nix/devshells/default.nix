# Aggregate profile: rust + android + engine + tools.
# This is what plain `nix develop` (no profile name) and direnv load.
{...}: {
  perSystem = {
    rustDev,
    androidDev,
    engineDev,
    toolsDev,
    ...
  }: let
    motd = profile: ''
      {202}Susanoo{reset} — open RPG Maker XP/VX/VX Ace launcher
      Profile: ${profile}
      Project root: $PRJ_ROOT

      Quick start:
        rs-test              workspace tests
        rs-lint              clippy -D warnings
        android-ndk-info     NDK / SDK / JDK
        check                full local verification

      $(type -p menu &>/dev/null && menu)
    '';
  in {
    devshells.default = {
      devshell = {
        name = "susanoo";
        motd = motd "default = rust + android + tools";
        startup.load-rust-env.text = rustDev.rustStartup;
        startup.load-android-env.text = androidDev.androidStartup;
        startup.load-engine-env.text = engineDev.engineStartup;
        startup.load-tools-env.text = toolsDev.toolsStartup;
      };

      env = rustDev.rustEnv ++ androidDev.androidEnv ++ engineDev.engineEnv ++ toolsDev.toolsEnv;
      packages =
        rustDev.rustPackages
        ++ androidDev.androidPackages
        ++ engineDev.enginePackages
        ++ toolsDev.toolsPackages;
      commands =
        rustDev.rustCommands
        ++ androidDev.androidCommands
        ++ engineDev.engineCommands
        ++ toolsDev.toolsCommands;
    };
  };
}
