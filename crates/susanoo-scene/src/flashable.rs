//! `Flashable`: the flash a Sprite or a Viewport can be given.
//!
//! `Sprite#flash(color, duration)` (and `Viewport#flash`) starts a counter that
//! fades the colour's alpha from its value to zero over `duration` updates;
//! `flash(nil, duration)` is the "empty flash" which hides the element for the
//! same time. The state machine lived in `display/flashable.h`; the engine keeps
//! one handle per flashing element and asks here.

/// The flash colour, straight (not premultiplied), 0..1.
pub type Color = [f64; 4];

/// One element's flash.
#[derive(Debug, Clone, PartialEq)]
pub struct Flash {
    color: Color,
    /// The alpha the flash started with; the fade scales it.
    alpha: f64,
    duration: i32,
    counter: i32,
    flashing: bool,
    /// An empty flash draws nothing but hides what it is on.
    empty: bool,
}

impl Default for Flash {
    fn default() -> Self {
        Self {
            color: [0.0; 4],
            alpha: 0.0,
            duration: 0,
            counter: 0,
            flashing: false,
            empty: false,
        }
    }
}

impl Flash {
    /// `flash(color, duration)`: a duration below one is ignored (upstream
    /// returns without touching anything, not even an ongoing flash).
    pub fn start(&mut self, color: Option<Color>, duration: i32) {
        if duration < 1 {
            return;
        }
        self.flashing = true;
        self.duration = duration;
        self.counter = 0;
        if color.is_none() {
            self.empty = true;
            return;
        }
        let color = color.expect("checked");
        self.color = color;
        self.alpha = color[3];
    }

    /// One `update`: the counter runs to `duration`, then everything is reset.
    pub fn update(&mut self) {
        if !self.flashing {
            return;
        }
        self.counter += 1;
        if self.counter > self.duration {
            self.color = [0.0; 4];
            self.flashing = false;
            self.empty = false;
            return;
        }
        if self.empty {
            return;
        }
        let progress = f64::from(self.counter) / f64::from(self.duration);
        self.color[3] = self.alpha * (1.0 - progress);
    }

    /// The colour to draw with (alpha faded); zero when not flashing.
    pub fn color(&self) -> Color {
        self.color
    }

    /// Whether a flash is running.
    pub fn flashing(&self) -> bool {
        self.flashing
    }

    /// Whether it is the empty flash that hides the element.
    pub fn empty(&self) -> bool {
        self.empty
    }

    /// The flash as a frame reads it: whether there is one at all, the colour
    /// the shader mixes in (its alpha faded), and whether it hides the element.
    /// `Flashable::flashing`, `flashColor()` and `emptyFlash()` in one value.
    pub fn face(&self) -> Face {
        Face {
            flashing: self.flashing,
            color: self.color.map(|channel| channel as f32),
            hides: self.empty,
        }
    }
}

/// What a flash adds to a frame.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Face {
    pub flashing: bool,
    /// The colour to mix in, 0..1 (straight, not premultiplied).
    pub color: [f32; 4],
    /// The empty flash: nothing is drawn at all.
    pub hides: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_alpha_fades_to_zero_over_the_duration() {
        let mut flash = Flash::default();
        flash.start(Some([1.0, 0.5, 0.25, 0.8]), 4);
        assert!(flash.flashing());
        assert_eq!(flash.color()[3], 0.8, "the first update is one step in");
        flash.update();
        assert!((flash.color()[3] - 0.6).abs() < 1e-12);
        flash.update();
        assert!((flash.color()[3] - 0.4).abs() < 1e-12);
        flash.update();
        assert!((flash.color()[3] - 0.2).abs() < 1e-12);
        flash.update();
        assert_eq!(flash.color()[3], 0.0, "the last step reaches zero");
        assert!(flash.flashing());
        // The counter passes the duration on the next step: everything resets.
        flash.update();
        assert!(!flash.flashing());
        assert_eq!(flash.color(), [0.0; 4]);
    }

    #[test]
    fn the_colour_channels_are_kept_while_the_alpha_fades() {
        let mut flash = Flash::default();
        flash.start(Some([0.1, 0.2, 0.3, 1.0]), 2);
        flash.update();
        assert_eq!(flash.color()[..3], [0.1, 0.2, 0.3]);
        assert!((flash.color()[3] - 0.5).abs() < 1e-12);
    }

    #[test]
    fn an_empty_flash_hides_without_a_colour() {
        let mut flash = Flash::default();
        flash.start(None, 3);
        assert!(flash.flashing());
        assert!(flash.empty());
        flash.update();
        assert_eq!(flash.color(), [0.0; 4], "nothing to draw");
        assert!(flash.empty(), "still hiding");
        while flash.flashing() {
            flash.update();
        }
        assert!(!flash.empty());
    }

    #[test]
    fn a_short_duration_is_ignored_entirely() {
        let mut flash = Flash::default();
        flash.start(Some([1.0, 1.0, 1.0, 1.0]), 5);
        flash.update();
        let before = flash.clone();
        flash.start(Some([0.0, 0.0, 0.0, 1.0]), 0);
        assert_eq!(flash, before, "duration 0 changes nothing");
        flash.start(None, -3);
        assert_eq!(flash, before);
    }

    #[test]
    fn update_without_a_flash_does_nothing() {
        let mut flash = Flash::default();
        flash.update();
        assert_eq!(flash, Flash::default());
    }

    #[test]
    fn a_second_flash_restarts_the_counter() {
        let mut flash = Flash::default();
        flash.start(Some([1.0, 1.0, 1.0, 1.0]), 10);
        flash.update();
        flash.update();
        flash.start(Some([0.0, 1.0, 0.0, 1.0]), 2);
        assert_eq!(flash.color(), [0.0, 1.0, 0.0, 1.0]);
        flash.update();
        assert!((flash.color()[3] - 0.5).abs() < 1e-12);
    }

    #[test]
    fn the_face_is_what_the_frame_reads() {
        let mut flash = Flash::default();
        assert_eq!(flash.face(), Face::default());
        flash.start(Some([0.0, 0.0, 1.0, 0.5]), 4);
        assert_eq!(
            flash.face(),
            Face {
                flashing: true,
                color: [0.0, 0.0, 1.0, 0.5],
                hides: false,
            }
        );
        flash.start(None, 4);
        assert!(flash.face().hides && flash.face().flashing);
        assert_eq!(
            flash.face().color,
            [0.0, 0.0, 1.0, 0.5],
            "no colour of its own"
        );
    }
}
