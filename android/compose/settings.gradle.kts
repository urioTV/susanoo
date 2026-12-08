// The Compose launcher build, kept apart from the legacy Gradle-free APK
// (android/build-apk.sh) until the cutover. One application, one launcher
// icon, one application id: dev.susanoo.app in both paths.
pluginManagement {
    repositories {
        // Official repositories only. google() is AGP, AndroidX and Compose;
        // mavenCentral() is Kotlin; the plugin portal is the Kotlin plugin's.
        google {
            content {
                includeGroupByRegex("com\\.android.*")
                includeGroupByRegex("com\\.google.*")
                includeGroupByRegex("androidx.*")
            }
        }
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}

rootProject.name = "susanoo-compose"
include(":app")
