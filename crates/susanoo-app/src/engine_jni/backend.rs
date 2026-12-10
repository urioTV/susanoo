//! Which engine runs a game, decided from the run's request and the build.
//!
//! The Android application is a WASI host: the game, its Ruby VM and the RGSS
//! classes run in the guest this build embeds. The native engine is the
//! reference the guest is compared with, not a second runtime a player can end
//! up in by accident: an APK cannot quietly fall back to it when the guest is
//! missing or refuses the game. A user sees a clear failure instead.
//!
//! * Android, release build: the guest, and nothing else. `debug.susanoo.backend`
//!   can only ask for the guest; asking for the native engine is refused.
//! * Android, development build (`PROFILE=debug`, `debug_assertions`): the
//!   guest by default, and the native engine only when the run names it
//!   explicitly (`debug.susanoo.backend=native`). That is the comparison mode
//!   used to take the same picture on both runtimes; it is never the default,
//!   and a build without a guest runs nothing until it is asked for.
//! * Desktop: the developer harness, where the native engine is the reference
//!   and the guest is opt-in (`SUSANOO_BACKEND=wasm`).
//!
//! The decision is a pure function of those inputs so the policy is tested on
//! the host, without a device.

/// Where this build runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Platform {
    Android,
    Desktop,
}

/// What the run is allowed to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    /// Boot the game in the embedded WASI guest.
    Guest,
    /// Boot the game in the native engine. `comparison` says this is a
    /// development build's explicit comparison run, not a fallback.
    Native { comparison: bool },
    /// Run nothing and tell the host why: no silent native fallback.
    Refused(String),
}

/// The build's own properties, as [`choose`] needs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Build {
    pub(crate) platform: Platform,
    /// A guest bundle is embedded in this library (`wasm-host` plus the AOT
    /// module and the Ruby archive).
    pub(crate) guest_available: bool,
    /// A development build (`debug_assertions`): the only build that may run
    /// the native engine for comparison.
    pub(crate) comparison_build: bool,
}

/// The run's request (`debug.susanoo.backend` / `SUSANOO_BACKEND`), as the
/// setting helper returned it (trimmed and lower-cased here).
pub(crate) fn choose(build: Build, asked: Option<&str>) -> Choice {
    let asked = asked.map(str::trim).map(str::to_ascii_lowercase);
    let asked = asked.as_deref();
    match build.platform {
        Platform::Android => choose_android(build, asked),
        Platform::Desktop => choose_desktop(build, asked),
    }
}

fn choose_android(build: Build, asked: Option<&str>) -> Choice {
    match asked {
        Some("native") => {
            if !build.comparison_build {
                return Choice::Refused(
                    "the native engine is not part of a release Android build; \
                     this build runs games in the WASI guest only"
                        .to_string(),
                );
            }
            if !build.guest_available {
                // The comparison build is the one without a guest: it exists
                // to run the reference engine, and only when explicitly asked.
                crate::host::log(
                    "wasm: this development build embeds no guest; running the \
                     native engine because the run asked for it",
                );
            }
            Choice::Native { comparison: true }
        }
        Some("wasm") | None | Some("") => {
            if build.guest_available {
                Choice::Guest
            } else if build.comparison_build {
                Choice::Refused(
                    "this build embeds no WASI guest; set debug.susanoo.backend=native \
                     in a development build to run the native engine for comparison"
                        .to_string(),
                )
            } else {
                Choice::Refused(
                    "this build embeds no WASI guest, and a release Android build \
                     does not run the native engine; refusing to start the game"
                        .to_string(),
                )
            }
        }
        Some(other) => Choice::Refused(format!(
            "unknown backend \"{other}\" (wasm, native); this build will not \
             silently fall back to another engine"
        )),
    }
}

/// The desktop harness: the native engine is the reference it was ported
/// against and the guest is opt-in. It is a developer tool, not a product, so
/// an unknown value keeps the reference engine instead of refusing the run.
fn choose_desktop(build: Build, asked: Option<&str>) -> Choice {
    match asked {
        Some("wasm") => {
            if build.guest_available {
                Choice::Guest
            } else {
                Choice::Refused(
                    "the WASI guest was asked for, but this build embeds no guest \
                     bundle"
                        .to_string(),
                )
            }
        }
        Some("native") | None | Some("") => Choice::Native { comparison: false },
        Some(other) => {
            crate::host::log(&format!(
                "wasm: unknown backend \"{other}\" (wasm, native); \
                 keeping the native engine"
            ));
            Choice::Native { comparison: false }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RELEASE_PHONE: Build = Build {
        platform: Platform::Android,
        guest_available: true,
        comparison_build: false,
    };
    const DEBUG_PHONE: Build = Build {
        platform: Platform::Android,
        guest_available: true,
        comparison_build: true,
    };
    const RELEASE_PHONE_WITHOUT_GUEST: Build = Build {
        platform: Platform::Android,
        guest_available: false,
        comparison_build: false,
    };
    const DEBUG_PHONE_WITHOUT_GUEST: Build = Build {
        platform: Platform::Android,
        guest_available: false,
        comparison_build: true,
    };

    fn refused(choice: &Choice, needle: &str) {
        match choice {
            Choice::Refused(reason) => assert!(
                reason.contains(needle),
                "the refusal names {needle:?}: {reason}"
            ),
            other => panic!("expected a refusal naming {needle:?}, got {other:?}"),
        }
    }

    #[test]
    fn a_release_android_build_runs_games_in_the_guest_without_being_asked() {
        assert_eq!(choose(RELEASE_PHONE, None), Choice::Guest);
        assert_eq!(choose(RELEASE_PHONE, Some("")), Choice::Guest);
        assert_eq!(choose(RELEASE_PHONE, Some(" wasm ")), Choice::Guest);
        assert_eq!(choose(RELEASE_PHONE, Some("WASM")), Choice::Guest);
    }

    #[test]
    fn a_release_android_build_never_runs_the_native_engine() {
        let choice = choose(RELEASE_PHONE, Some("native"));
        refused(&choice, "release Android build");
        // Even a request with different case or padding is the same request.
        refused(
            &choose(RELEASE_PHONE, Some(" NATIVE ")),
            "release Android build",
        );
    }

    #[test]
    fn a_release_android_build_without_a_guest_refuses_instead_of_running_native() {
        let choice = choose(RELEASE_PHONE_WITHOUT_GUEST, None);
        refused(&choice, "does not run the native engine");
        refused(
            &choose(RELEASE_PHONE_WITHOUT_GUEST, Some("wasm")),
            "does not run the native engine",
        );
        refused(
            &choose(RELEASE_PHONE_WITHOUT_GUEST, Some("native")),
            "release Android build",
        );
    }

    #[test]
    fn a_development_android_build_defaults_to_the_guest_and_compares_only_when_asked() {
        assert_eq!(choose(DEBUG_PHONE, None), Choice::Guest);
        assert_eq!(
            choose(DEBUG_PHONE, Some("native")),
            Choice::Native { comparison: true }
        );
    }

    #[test]
    fn a_development_android_build_without_a_guest_needs_a_explicit_comparison_run() {
        let choice = choose(DEBUG_PHONE_WITHOUT_GUEST, None);
        refused(&choice, "debug.susanoo.backend=native");
        assert_eq!(
            choose(DEBUG_PHONE_WITHOUT_GUEST, Some("native")),
            Choice::Native { comparison: true }
        );
        refused(
            &choose(DEBUG_PHONE_WITHOUT_GUEST, Some("wasm")),
            "embeds no WASI guest",
        );
    }

    #[test]
    fn an_unknown_value_never_falls_back_on_android() {
        refused(&choose(RELEASE_PHONE, Some("vulkan")), "unknown backend");
        refused(&choose(DEBUG_PHONE, Some("vulkan")), "unknown backend");
    }

    #[test]
    fn the_desktop_harness_keeps_the_native_engine_as_its_reference() {
        let desktop = Build {
            platform: Platform::Desktop,
            guest_available: false,
            comparison_build: true,
        };
        assert_eq!(choose(desktop, None), Choice::Native { comparison: false });
        assert_eq!(
            choose(desktop, Some("native")),
            Choice::Native { comparison: false }
        );
        refused(&choose(desktop, Some("wasm")), "embeds no guest bundle");
        assert_eq!(
            choose(
                Build {
                    guest_available: true,
                    ..desktop
                },
                Some("wasm")
            ),
            Choice::Guest
        );
    }
}
