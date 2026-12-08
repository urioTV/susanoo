// Root of the Compose launcher build. Every plugin version is pinned in
// gradle/libs.versions.toml; the Gradle that runs this build comes from the
// Nix devshell (nix/devshells/android.nix), not from a wrapper download.
plugins {
    alias(libs.plugins.android.application) apply false
    alias(libs.plugins.kotlin.android) apply false
    alias(libs.plugins.kotlin.compose) apply false
}
