# The Compose launcher build

This directory is the application's Gradle build: Kotlin, Jetpack Compose, the
launcher (`dev.susanoo.app.launcher`, the icon entry) and the engine host
(`engine/kotlin`, `dev.susanoo.app.engine.GameActivity`, process `:engine`). It
also still carries `SmokeActivity`, a development screen that proves the
toolchain draws on the emulator; it is not an entry point any more.

This is the shipped application: the launcher icon opens
`dev.susanoo.app.launcher.LauncherActivity`, and a game runs in `:engine` under
the Kotlin host in `engine/kotlin` over the JNI session in `engine/jni`. The
regular build entrypoint is `android/dev/install.sh` ->
`android/compose/build-apk.sh`, which builds Ruby and the engine and lets
Gradle package the APK. The retired NativeActivity shell (`android/app`, the
Gradle-free `build-apk.sh`) is gone; it could no longer load an engine whose
Rust `android_main` was removed.

## Versions (all pinned)

| Piece | Version | Pinned by |
|---|---|---|
| Gradle | 8.14.6 | `nix/devshells/android.nix` (`gradle` from the flake's nixpkgs; `flake.lock`) |
| JDK | 21 | `nix/devshells/android.nix` (`jdk21`) |
| Android SDK platform | 35 | `nix/devshells/android.nix` (`composeAndroidPackages`) |
| Android build-tools | 35.0.0 | ditto, and `buildToolsVersion` in `app/build.gradle.kts` |
| Android Gradle Plugin | 8.13.2 | `gradle/libs.versions.toml` |
| Kotlin (+ Compose compiler plugin) | 2.2.21 | `gradle/libs.versions.toml` |
| Jetpack Compose BOM | 2025.06.01 | `gradle/libs.versions.toml` |
| androidx.activity:activity-compose | 1.10.1 | `gradle/libs.versions.toml` |
| minSdk / targetSdk / versionCode / versionName | 28 / 35 / 1001 / 0.1.0 | `app/build.gradle.kts` (the values `build-apk.sh` uses) |
| ABIs | `arm64-v8a`, `x86_64` | `app/build.gradle.kts` (`ndk.abiFilters`, as `build-apk.sh` packs) |
| NDK (for stripping only) | 29.0.14206865 | `app/build.gradle.kts` (`ndkVersion`, the devshell's NDK) |

There is no Gradle wrapper on purpose: the Gradle that runs the build is the
Nix devshell's, and `build-smoke.sh` refuses a Gradle older than the 8.13 AGP
8.13.2 needs (and a JDK older than 17). AGP, Kotlin and AndroidX come from the
official repositories only: Google Maven (`google()`), Maven Central, and the
Gradle plugin portal for the Kotlin plugin. They are downloaded into
`$GRADLE_USER_HOME`, which the devshell points at the project (`.gradle/`,
untracked); the SDK in the Nix store is never written to
(`android.builder.sdkDownload=false`).

## Entrypoints

```sh
# build and verify the APK only
nix develop .#android --option builders '' -c ./android/compose/build-smoke.sh

# build, install in place on emulator-5554
nix develop .#android --option builders '' -c ./android/compose/build-smoke.sh --install

# build, install, launch, and check the Compose screen on emulator-5554
nix develop .#android --option builders '' -c ./android/compose/build-smoke.sh --smoke
```

The devshell also exposes `compose-build` and `compose-smoke`, which do the
same from the repository root.

`SERIAL` must name an emulator (`emulator-*`); the default is `emulator-5554`.
The script never uninstalls: an existing `dev.susanoo.app` install, its saves
and its game library stay as they are. If `INSTALL_FAILED_UPDATE_INCOMPATIBLE`
appears, the installed copy was signed with a different key — that is a
question for the owner, not a reason to `adb uninstall`.

How it is checked, without a human looking at the screen:

1. `apksigner verify` and the signer's SHA-256 against `android/debug.keystore`;
2. `aapt2 dump badging`: `package: dev.susanoo.app`, `launchable-activity:
   dev.susanoo.app.launcher.LauncherActivity` (the icon entry),
   **no** `native-code` line for the engine, and exactly the shared-storage
   permissions (`MANAGE_EXTERNAL_STORAGE`, `READ_EXTERNAL_STORAGE`,
   `WRITE_EXTERNAL_STORAGE`) plus androidx.core's own signature-level one;
3. `adb install -r`, then the icon path: `monkey -p … -c LAUNCHER`, the resumed
   activity must be `LauncherActivity`, its Compose tree (`launcher-root`,
   `library-screen`) must be on the screen, and a screenshot is taken
   (`app/build/launcher-screen.png`); `MANAGE_EXTERNAL_STORAGE` is granted with
   `appops … --uid` first, as the player's ALLOW ACCESS does;
4. the development screen: `am start -n dev.susanoo.app/.SmokeActivity` (debug
   builds export it), its log line `smoke: dev.susanoo.app composed …` from tag
   `SusanooCompose`, and its Compose nodes (`smoke-root`, `smoke-title`,
   `smoke-subtitle`, `smoke-build`, `smoke-tap`) in `uiautomator dump`;
5. a real tap on the smoke button (`input tap` at the node's bounds) and a
   second dump showing `TAPPED 1` — Compose receives input, not just draws;
6. screenshots, `app/build/{launcher,smoke}-screen.png`.

Artifacts (all untracked, under `app/build/`): `outputs/apk/debug/app-debug.apk`
and `certs.txt`, `badging.txt`, `launcher-window.xml`, `launcher-screen.png`,
`smoke-logcat.txt`, `smoke-window.xml`, `smoke-window-after-tap.xml`,
`smoke-screen.png`.

The APK carries no engine library (`libsusanoo.so`, `libruby.so`) yet; the only
native library is Compose's own `libandroidx.graphics.path.so`. The script
fails if the engine libraries appear (that is `build-apk.sh`'s path) or if the
permissions are not exactly the set above.

## Staged native libraries

`app/build.gradle.kts` adds `src/main/jniLibs` and `../../out/lib` (what
`android/compose/build-apk.sh` produces) as `jniLibs` source directories, overridable
with `-Psusanoo.jniLibsDir=…`. Both may be empty: this APK is Compose only and
needs no Rust build. At the cutover the engine stages `libsusanoo.so` and
`libruby.so` there (and the manifest gains `android.app.lib_name` and the
storage permissions). The manifest deliberately has neither today, so a smoke
APK cannot look like it starts an engine it does not have.

Native libraries are packed with `useLegacyPackaging = true`, matching the
legacy shell's `android:extractNativeLibs="true"`.

## Layout

```
android/compose/
├── build-smoke.sh             build, verify, install, smoke-check
├── settings.gradle.kts        plugin and dependency repositories
├── build.gradle.kts           root project (plugins declared, not applied)
├── gradle.properties          AndroidX, no SDK download, cache settings
├── gradle/libs.versions.toml  every version above
├── README.md                  this file
└── app/
    ├── build.gradle.kts       the application: ids, signing, jniLibs, Compose
    └── src/main/
        ├── AndroidManifest.xml
        └── kotlin/dev/susanoo/app/SmokeActivity.kt
```

The module has no resources of its own: `../app/res` is added as a resource
source directory, so the APK carries the existing `@mipmap/ic_launcher` and
`@string/app_name` — one launcher icon in both build paths.

## What this slice does not do

- It does not start the engine, read a game library, or ask for storage
  access — the placeholder screen does none of those, and the APK has no
  native code.
- `android/app` and the Gradle-free `build-apk.sh` are gone: the NativeActivity
  shell could not load an engine whose `android_main` was removed.
- It does not ship a release signing configuration: debug and release both use
  the project's debug key (`android/debug.keystore`, created by
  `build-smoke.sh` exactly as `build-apk.sh` creates it) so the two build paths
  stay install-compatible.
