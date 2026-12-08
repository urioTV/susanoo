# Emulator profile: Android emulator + an x86_64 system image.
#
# Separate from `default` because the system image is a large download that
# only emulator users need. The engine is built natively for x86_64
# (ABI=x86_64), so the emulator runs it under KVM without ARM translation.
#
#   nix develop .#emulator -c android/emulator.sh start
#
# AVDs live in $PRJ_ROOT/.android, not in ~/.android.
{...}: {
  perSystem = {
    pkgs,
    androidDev,
    ...
  }: let
    apiLevel = "35";

    emulatorComposition = pkgs.androidenv.composeAndroidPackages {
      platformVersions = [apiLevel];
      includeEmulator = true;
      includeSystemImages = true;
      systemImageTypes = ["google_apis"];
      abiVersions = ["x86_64"];
      includeNDK = false;
      includeSources = false;
    };

    emulatorSdkRoot = "${emulatorComposition.androidsdk}/libexec/android-sdk";
  in {
    devshells.emulator = {
      devshell = {
        name = "susanoo-emulator";
        motd = ''
          {202}Susanoo{reset} — Android emulator (API ${apiLevel}, x86_64)
          Project root: $PRJ_ROOT

            android/emulator.sh start          headless emulator
            android/emulator.sh start --window with a window
            android/emulator.sh push-game DIR  copy a game to the emulator

          $(type -p menu &>/dev/null && menu)
        '';
      };
      env = [
        {
          name = "SUSANOO_EMULATOR_SDK";
          value = emulatorSdkRoot;
        }
        {
          name = "SUSANOO_EMULATOR_API";
          value = apiLevel;
        }
        {
          name = "ANDROID_EMULATOR_HOME";
          eval = "$PRJ_ROOT/.android";
        }
        {
          name = "ANDROID_AVD_HOME";
          eval = "$PRJ_ROOT/.android/avd";
        }
      ];
      packages = [
        emulatorComposition.androidsdk
        pkgs.android-tools
      ];
      commands = androidDev.androidCommands;
    };
  };
}
