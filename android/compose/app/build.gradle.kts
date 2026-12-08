import org.jetbrains.kotlin.gradle.dsl.JvmTarget

// The one Android application. Today it is a smoke screen the launcher will
// replace; the legacy Gradle-free APK (android/build-apk.sh) still builds the
// shipped app until the cutover. Both use the same application id, version
// code and signing key, so either one updates the other in place.
plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.android)
    alias(libs.plugins.kotlin.compose)
}

android {
    namespace = "dev.susanoo.app"
    compileSdk = 35
    // Pinned to what the Nix androidenv composition ships (nix/devshells/
    // android.nix); `android.builder.sdkDownload=false` refuses to fetch one.
    buildToolsVersion = "35.0.0"
    ndkVersion = "29.0.14206865"

    defaultConfig {
        applicationId = "dev.susanoo.app"
        minSdk = 28
        targetSdk = 35
        // The same numbers android/build-apk.sh packs, so an install of one
        // updates the other in place instead of being refused as a downgrade.
        versionCode = (project.findProperty("susanoo.versionCode") as String? ?: "1001").toInt()
        versionName = project.findProperty("susanoo.versionName") as String? ?: "0.1.1"
        // The ABIs android/build-apk.sh packs by default; the engine is not
        // built for 32-bit ARM or x86.
        ndk {
            abiFilters += listOf("arm64-v8a", "x86_64")
        }
    }

    sourceSets {
        getByName("main") {
            // A source root of its own: the legacy shell in android/app/java is
            // not part of this APK. The engine host lives in engine/kotlin so
            // the Kotlin side of the engine has one home.
            java.srcDirs("src/main/kotlin", "../../../engine/kotlin")
            // The launcher icon and app_name live in this module now (moved
            // from the retired NativeActivity shell): one icon, one app.
            res.srcDirs("src/main/res")
            // The SoundFont the engine loads, staged by android/compose/
            // build-apk.sh (the smoke build leaves the directory empty).
            assets.srcDirs(
                project.findProperty("susanoo.assetsDir") as String? ?: "../../out/assets",
            )
            // Native libraries come from a staged directory. It is allowed to
            // be absent or empty: this APK is Compose only and needs no Rust
            // build. The cutover stages libsusanoo.so + libruby.so here
            // (android/out/lib is what android/build-apk.sh produces today).
            jniLibs.srcDirs(
                "src/main/jniLibs",
                project.findProperty("susanoo.jniLibsDir") as String? ?: "../../out/lib",
            )
        }
        getByName("test") {
            // The engine host's own tests (engine/test) are plain JVM tests:
            // they record a fake engine, so no .so and no device are needed.
            java.srcDirs("src/test/kotlin", "../../../engine/test")
        }
    }

    signingConfigs {
        // android/debug.keystore is the project's debug key: the very file
        // android/build-apk.sh signs with, created there with the same alias,
        // passwords and distinguished name. Reusing it is what keeps a switch
        // between the two build paths an in-place update.
        val store = rootProject.file("../debug.keystore")
        if (!store.isFile) {
            throw GradleException(
                "missing ${store.path}: run android/compose/build-smoke.sh, " +
                    "which creates it exactly as android/build-apk.sh does",
            )
        }
        create("susanooDebug") {
            storeFile = store
            storePassword = "android"
            keyAlias = "androiddebugkey"
            keyPassword = "android"
        }
        // The distribution key. It never lives in the tree: CI writes it from
        // the repository's secrets, and android/compose/build-apk.sh passes it
        // with SIGNING=release. Without it, release builds keep the debug key.
        val releaseStore = System.getenv("SUSANOO_RELEASE_KEYSTORE")?.takeIf { it.isNotBlank() }
        if (releaseStore != null) {
            create("susanooRelease") {
                storeFile = file(releaseStore)
                storePassword = System.getenv("SUSANOO_RELEASE_STORE_PASSWORD")
                keyAlias = System.getenv("SUSANOO_RELEASE_KEY_ALIAS")
                keyPassword = System.getenv("SUSANOO_RELEASE_KEY_PASSWORD")
            }
        }
    }

    buildTypes {
        getByName("debug") {
            signingConfig = signingConfigs.getByName("susanooDebug")
            isDebuggable = true
        }
        getByName("release") {
            // The distribution build: not debuggable, signed with the release
            // key when one is given. No shrinking, so the APK can be checked
            // exactly as it is packaged.
            signingConfig = signingConfigs.findByName("susanooRelease") ?: signingConfigs.getByName("susanooDebug")
            isMinifyEnabled = false
            isShrinkResources = false
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    // The engine's picture needs its .so files extracted; keep the legacy
    // packaging so native libraries behave the same in both paths.
    packaging {
        jniLibs {
            useLegacyPackaging = true
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(JvmTarget.JVM_17)
    }
}

dependencies {
    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.graphics)
    implementation(libs.androidx.compose.material3)

    // JVM tests only: junit is the runner, org.json is for the Kotlin data
    // slice's JSON tests.
    testImplementation(libs.junit4)
    testImplementation(libs.json)
}
