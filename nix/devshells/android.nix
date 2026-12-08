# Android profile: NDK + SDK + JDK + Gradle + cargo-ndk.
#
# SDK and NDK come from nixpkgs androidenv (`composeAndroidPackages`) rather
# than a manual `sdkmanager` — the nixpkgs builds are patched for NixOS, so
# `aapt2`, `adb` and the NDK tools actually run.
#
# Exposes:
#   _module.args.androidDev — pieces reused elsewhere
#   devshells.android       — standalone `nix develop .#android` profile
{...}: {
  perSystem = {pkgs, ...}: let
    ndkVersion = "29.0.14206865";

    androidComposition = pkgs.androidenv.composeAndroidPackages {
      buildToolsVersions = ["35.0.0"];
      platformVersions = ["35"];
      includeNDK = true;
      inherit ndkVersion;
      includeEmulator = false;
      includeSystemImages = false;
      includeSources = false;
      abiVersions = ["arm64-v8a"];
    };

    androidSdk = androidComposition.androidsdk;

    # androidenv's `androidsdk` installs its payload in $out/libexec/android-sdk.
    sdkRoot = "${androidSdk}/libexec/android-sdk";
    ndkRoot = "${sdkRoot}/ndk/${ndkVersion}";

    androidPackages = with pkgs; [
      androidSdk
      jdk21
      gradle
      cargo-ndk
      android-tools # adb, fastboot
      unzip
      which
    ];

    androidEnv = [
      {
        name = "ANDROID_HOME";
        value = sdkRoot;
      }
      {
        name = "ANDROID_SDK_ROOT";
        value = sdkRoot;
      }
      {
        name = "ANDROID_NDK_HOME";
        value = ndkRoot;
      }
      {
        name = "ANDROID_NDK_ROOT";
        value = ndkRoot;
      }
      {
        name = "JAVA_HOME";
        eval = "${pkgs.jdk21.home}";
      }
      # Keep the Gradle cache inside the project instead of ~/.gradle.
      {
        name = "GRADLE_USER_HOME";
        eval = "$PRJ_ROOT/.gradle";
      }
      # cargo-ndk: default API level for aarch64.
      {
        name = "CARGO_NDK_ANDROID_API_LEVEL";
        value = "24";
      }
    ];

    androidStartup = ''
      if [ -z "''${ANDROID_DEVSHELL_INITIALIZED:-}" ]; then
        ANDROID_DEVSHELL_INITIALIZED=1

        if [ -d "$ANDROID_NDK_HOME" ]; then
          echo "android: NDK ${ndkVersion} -> $ANDROID_NDK_HOME"
        else
          echo "android: NO NDK at $ANDROID_NDK_HOME - check composeAndroidPackages" >&2
        fi

        if [ -d "$ANDROID_HOME/platform-tools" ]; then
          echo "android: SDK -> $ANDROID_HOME"
        else
          echo "android: NO platform-tools in $ANDROID_HOME" >&2
        fi

        # Gradle needs a writable cache directory.
        mkdir -p "$GRADLE_USER_HOME"

        if command -v gradle >/dev/null; then
          echo "android: gradle $(gradle --version 2>/dev/null | sed -n 's/^Gradle //p' | head -1) (Compose build -> android/compose)"
        fi
      fi
    '';

    androidCommands = [
      {
        name = "android-ndk-info";
        category = "android";
        help = "Show NDK, SDK, JDK and cargo-ndk with their versions";
        command = ''
          echo "ANDROID_HOME    = $ANDROID_HOME"
          echo "ANDROID_NDK_HOME= $ANDROID_NDK_HOME"
          echo "JAVA_HOME       = $JAVA_HOME"
          echo
          "$ANDROID_NDK_HOME/ndk-build" --version 2>/dev/null | head -1 || true
          "$ANDROID_HOME/platform-tools/adb" --version 2>/dev/null | head -1 || true
          cargo ndk --version 2>/dev/null || true
          java -version 2>&1 | head -1
          gradle --version 2>/dev/null | sed -n 's/^Gradle /gradle          = /p' | head -1 || true
        '';
      }
      # The Compose launcher (android/compose): Gradle, Kotlin and Compose,
      # with the same SDK/NDK/JDK this profile exports. The APK is only built
      # and verified here; `compose-smoke` installs it on emulator-5554.
      {
        name = "compose-build";
        category = "android";
        help = "Build and verify the Kotlin/Compose launcher APK (Gradle)";
        command = "cd \"$PRJ_ROOT\" && ./android/compose/build-smoke.sh";
      }
      {
        name = "compose-smoke";
        category = "android";
        help = "Build the Compose APK, install and start it on emulator-5554";
        command = "cd \"$PRJ_ROOT\" && ./android/compose/build-smoke.sh --smoke";
      }
      {
        name = "android-targets";
        category = "android";
        help = "Build the workspace for arm64-v8a via cargo-ndk";
        command = "cd \"$PRJ_ROOT\" && cargo ndk -t arm64-v8a build --release \"$@\"";
      }
      {
        name = "android-devices";
        category = "android";
        help = "List attached devices (adb devices)";
        command = "$ANDROID_HOME/platform-tools/adb devices -l";
      }
    ];

    androidDev = {
      inherit androidPackages androidCommands androidEnv androidStartup;
      inherit androidSdk;
    };

    motd = profile: ''
      {202}Susanoo{reset} — open RPG Maker XP/VX/VX Ace launcher
      Profile: ${profile}
      Project root: $PRJ_ROOT

      $(type -p menu &>/dev/null && menu)
    '';
  in {
    _module.args = {inherit androidDev;};

    devshells.android = {
      devshell = {
        name = "susanoo-android";
        motd = motd "android (NDK ${ndkVersion}, SDK 35, JDK 21, Gradle + Compose)";
        startup.load-android-env.text = androidStartup;
      };
      env = androidEnv;
      packages = androidPackages;
      commands = androidCommands;
    };
  };
}
