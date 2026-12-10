//! The guest's frame clock: the game's own frame rate, the host's speed
//! multiplier, and the wait between two frames.
//!
//! A native engine paces itself: its frame cycle waits for the next frame while
//! it owns the loop (`graphics_engine.rs`, `crate::engine::speed`). A WASI guest
//! has no cycle of its own — the host calls `susanoo_guest_step` and is
//! therefore the one that must wait, with the same two numbers the native cycle
//! uses: the rate the game asks for (`susanoo_guest_frame_rate`) and the
//! player's speed multiplier (`EngineBridge.nativeSetSpeed`).
//!
//! The wait never accumulates a burst: a frame that overran (a long script
//! frame, a halt for the background, the host's pause) restarts the clock
//! instead of being followed by a run of catch-up frames, which is what a game
//! would feel as a stutter followed by a fast-forward.

use std::time::{Duration, Instant};

/// The fastest frame the loop runs, whatever rate a game reports: a broken rate
/// must not spin the host's thread.
const MAX_FRAME_RATE: i32 = 240;
/// The shortest wait between two frames.
const MIN_INTERVAL: Duration = Duration::from_micros(1_000);
/// The longest wait: a stopped rate is one frame per second, not a freeze.
const MAX_INTERVAL: Duration = Duration::from_secs(1);

/// How long one frame may take: `1 / (frame_rate * speed)`, clamped so that a
/// broken rate or a broken multiplier cannot spin or freeze the loop.
pub(super) fn interval(frame_rate: i32, speed: f64) -> Duration {
    let rate = f64::from(frame_rate.clamp(1, MAX_FRAME_RATE));
    let speed = if speed.is_finite() && speed > 0.0 {
        speed.clamp(0.01, 100.0)
    } else {
        1.0
    };
    Duration::from_secs_f64(1.0 / (rate * speed)).clamp(MIN_INTERVAL, MAX_INTERVAL)
}

/// When the next frame is due, if the frame just finished was due at `due`.
///
/// A frame that fell a whole interval behind restarts the clock at `now`
/// instead of queueing up the missed frames.
fn next_due(due: Instant, now: Instant, interval: Duration) -> Instant {
    if due + interval < now {
        now + interval
    } else {
        due + interval
    }
}

/// The loop's clock: the rate the game asks for and the time the next frame is
/// due.
pub(super) struct Pacer {
    frame_rate: i32,
    due: Instant,
}

impl Pacer {
    /// A clock whose first frame is due now (the game's scripts start on it).
    pub(super) fn new(frame_rate: i32) -> Self {
        Self {
            frame_rate,
            due: Instant::now(),
        }
    }

    /// Follows the game's own answer (`susanoo_guest_frame_rate`), which may
    /// change after a scene asks for another rate.
    pub(super) fn set_frame_rate(&mut self, frame_rate: i32) {
        self.frame_rate = frame_rate;
    }

    /// Starts the clock again: time spent halted or paused is not the game's.
    pub(super) fn restart(&mut self) {
        self.due = Instant::now();
    }

    /// Waits until the next frame is due.
    pub(super) fn wait(&mut self, speed: f64) {
        let interval = interval(self.frame_rate, speed);
        let now = Instant::now();
        self.due = next_due(self.due, now, interval);
        if let Some(wait) = self.due.checked_duration_since(now) {
            std::thread::sleep(wait);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn millis(interval: Duration) -> f64 {
        interval.as_secs_f64() * 1000.0
    }

    #[test]
    fn the_games_own_rate_decides_the_frame_time() {
        // 60 frames a second is the RGSS default, 40 is what RPG Maker XP asks
        // for.
        assert!((millis(interval(60, 1.0)) - 1000.0 / 60.0).abs() < 0.001);
        assert!((millis(interval(40, 1.0)) - 25.0).abs() < 0.001);
        assert!((millis(interval(20, 1.0)) - 50.0).abs() < 0.001);
    }

    #[test]
    fn the_speed_multiplier_shortens_every_frame() {
        let normal = interval(60, 1.0);
        let doubled = interval(60, 2.0);
        assert!((normal.as_secs_f64() / doubled.as_secs_f64() - 2.0).abs() < 0.001);
        // The host refuses an unusable multiplier; the loop does not trust it.
        assert_eq!(interval(60, 0.0), normal);
        assert_eq!(interval(60, -3.0), normal);
        assert_eq!(interval(60, f64::NAN), normal);
        assert_eq!(interval(60, f64::INFINITY), normal);
    }

    #[test]
    fn a_broken_rate_neither_spins_nor_freezes_the_loop() {
        // Zero and negative rates are one frame a second...
        assert_eq!(interval(0, 1.0), MAX_INTERVAL);
        assert_eq!(interval(-60, 1.0), MAX_INTERVAL);
        // ...and an absurd one runs no faster than the cap.
        assert_eq!(interval(1_000_000, 1.0), interval(MAX_FRAME_RATE, 1.0));
        // A monstrous multiplier is bounded by the shortest frame.
        assert_eq!(interval(240, 1e9), MIN_INTERVAL);
        // Nothing in the range runs longer than a second.
        assert_eq!(interval(1, 0.01), MAX_INTERVAL);
    }

    #[test]
    fn a_frame_that_overran_restarts_the_clock_instead_of_catching_up() {
        let t0 = Instant::now();
        let step = Duration::from_millis(16);

        // On time: the next frame follows one interval later.
        assert_eq!(next_due(t0, t0, step), t0 + step);
        // Late, but less than one whole frame: the phase is kept.
        assert_eq!(next_due(t0, t0 + Duration::from_millis(9), step), t0 + step);
        // A whole frame late (a long script frame, a halt): the clock starts
        // here, so the frames after it are not a burst.
        assert_eq!(
            next_due(t0, t0 + Duration::from_millis(40), step),
            t0 + Duration::from_millis(56)
        );
        assert_eq!(
            next_due(t0, t0 + Duration::from_secs(2), step),
            t0 + Duration::from_secs(2) + step
        );
    }

    #[test]
    fn a_new_rate_applies_to_the_next_wait() {
        let mut pacer = Pacer::new(60);
        pacer.set_frame_rate(40);
        let started = Instant::now();
        pacer.wait(1.0);
        // The first frame is due at once, so the wait is one 40 fps interval
        // (a slow machine may oversleep; it never runs early).
        assert!(started.elapsed() >= Duration::from_millis(20));
        // A restart forgets the accumulated time.
        pacer.restart();
        assert!(pacer.due >= Instant::now() - Duration::from_millis(1));
    }
}
