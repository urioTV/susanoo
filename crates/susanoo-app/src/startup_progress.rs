//! What the engine's start-up is doing, for the "Starting …" screen.
//!
//! The start-up runs on the engine's own thread and the window keeps drawing,
//! so the player needs a line that says where the work is. These are the
//! start-up's *real* steps (the SoundFont, the game folder's listing and path
//! cache, the fonts, the Ruby VM, the script runner), published as the steps
//! begin; nothing here estimates a percentage, because the start-up cannot
//! measure one.
//!
//! The value is a plain atomic: the engine's thread stores, the window's loop
//! loads once a frame.

use std::sync::atomic::{AtomicU8, Ordering};

/// The start-up's consecutive stages, in the order they happen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Nothing is starting: the library is up.
    Idle,
    /// The SoundFont is read and parsed (MIDI stays silent without it).
    Sounds,
    /// The game folder is listed and its path cache built.
    Files,
    /// The game's own fonts and the default `Font` are created.
    Fonts,
    /// The Ruby VM and the engine's classes are coming up.
    Engine,
    /// The runner runs `main` and the game draws its first frames.
    Running,
}

impl Stage {
    fn code(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Sounds => 1,
            Self::Files => 2,
            Self::Fonts => 3,
            Self::Engine => 4,
            Self::Running => 5,
        }
    }

    fn from_code(code: u8) -> Self {
        match code {
            1 => Self::Sounds,
            2 => Self::Files,
            3 => Self::Fonts,
            4 => Self::Engine,
            5 => Self::Running,
            _ => Self::Idle,
        }
    }

    /// The line the "Starting …" screen shows for this stage.
    pub fn text(self) -> &'static str {
        match self {
            Self::Idle => "Preparing the game...",
            Self::Sounds => "Loading the SoundFont...",
            Self::Files => "Reading the game's files...",
            Self::Fonts => "Loading the game's fonts...",
            Self::Engine => "Starting the Ruby engine...",
            Self::Running => "Running the game...",
        }
    }
}

static STAGE: AtomicU8 = AtomicU8::new(0);

/// Why the last start-up gave up, when it did: the message the library shows
/// when a game never reached its first frame.
static FAILURE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Remembers a start-up failure for the library to show.
pub fn set_failure(message: &str) {
    *FAILURE.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(message.to_string());
}

/// Takes the start-up failure, if the last start-up left one.
pub fn take_failure() -> Option<String> {
    FAILURE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .take()
}

/// Records the stage the start-up has reached.
pub fn set(stage: Stage) {
    STAGE.store(stage.code(), Ordering::Relaxed);
}

/// The stage the start-up has reached.
pub fn stage() -> Stage {
    Stage::from_code(STAGE.load(Ordering::Relaxed))
}

/// The line to show for the current stage.
pub fn text() -> &'static str {
    stage().text()
}

/// Goes back to [`Stage::Idle`]: no game is starting.
pub fn reset() {
    set(Stage::Idle);
}

/// Forgets the previous run's stage and failure: a new game is starting.
pub fn clear() {
    reset();
    let _ = take_failure();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_stage_has_its_own_line_and_round_trips() {
        let all = [
            Stage::Idle,
            Stage::Sounds,
            Stage::Files,
            Stage::Fonts,
            Stage::Engine,
            Stage::Running,
        ];
        let mut lines = Vec::new();
        for stage in all {
            assert_eq!(Stage::from_code(stage.code()), stage);
            assert!(!stage.text().is_empty());
            assert!(!stage.text().contains('%'), "{}", stage.text());
            lines.push(stage.text());
        }
        lines.sort_unstable();
        lines.dedup();
        assert_eq!(lines.len(), all.len(), "two stages share a line");
    }

    #[test]
    fn the_published_stage_is_the_one_last_set() {
        // A process-wide value: the test that reads it is the one that set it.
        reset();
        assert_eq!(stage(), Stage::Idle);
        set(Stage::Files);
        assert_eq!(stage(), Stage::Files);
        assert_eq!(text(), Stage::Files.text());
        reset();
    }
}
