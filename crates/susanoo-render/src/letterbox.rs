//! Where a game picture sits in a window, and what fills the bars around it.
//!
//! Susanoo keeps the picture's aspect ratio and centres it, so a 4:3 game on a
//! 20:9 phone has pillarbox bars on the left and right, and a 16:9 game on a
//! taller window has letterbox bars at the top and bottom. The bars used to be
//! black. This module is the geometry of the picture and of the glow that can
//! fill those bars instead: the glow is a soft light in the picture's own
//! colours, built from a handful of wide-area colour averages along each edge,
//! interpolated along the edge and faded out towards the window's border.
//!
//! The bars never show the picture itself — no copy, no stripes, no repeated
//! texture. The light must be unreadable by construction: its whole detail is
//! [`ZONES`] averages per edge, which no letter, face or sprite survives.
//!
//! The arithmetic of [`Letterbox::dst`] is the one `render.rs` has always used
//! to place the picture, so enabling the glow cannot move the picture or
//! change its size by a pixel.

/// How many colour zones one edge of the glow is built from.
///
/// Each zone is the average of one wide slice of the picture (a quarter of the
/// edge, extending [`ZONES`] slices deep), so four of them per edge are both
/// enough to follow a scene's palette and far too few to reproduce anything.
/// The zones of all four edges are produced by one `ZONES` x `ZONES` reduction
/// of the picture: the top row feeds the top edge, the bottom row the bottom
/// edge, and the first and last columns the two side edges.
pub const ZONES: u32 = 4;

/// How bright the glow is right at the picture's edge. Below one so the bars
/// stay behind the game; the light dims from here to nothing.
pub const GLOW: f32 = 0.85;

/// How far the glow's colours are pushed away from grey, 1.0 leaving an
/// average exactly as it is.
///
/// Wide averages wash out — a scene's reds and blues meet in a muddy grey — so
/// the glow restores some of the colour the averaging lost. It is a pure
/// saturation about the average's own luma, never a per-pixel lookup, so it
/// cannot bring detail back.
pub const SATURATION: f32 = 1.3;

/// The glow's strength `distance` pixels outside the picture, in a bar that is
/// `depth` pixels thick: 1 at the picture's edge and 0 at the window's border.
///
/// Squared, so the light hugs the picture and the outer part of a wide bar
/// stays almost black; that is what keeps a phone's tall bars calm instead of
/// making them a second picture. A bar thinner than a pixel (or a pixel inside
/// the picture) is not faded, so the picture's own edge is never dimmed by
/// this function.
pub fn fade(distance: f32, depth: f32) -> f32 {
    if depth <= 0.0 {
        return 1.0;
    }
    let t = (distance / depth).clamp(0.0, 1.0);
    (1.0 - t) * (1.0 - t)
}

/// The picture's place in the window, and the bars' geometry.
///
/// `dst` is exactly what `render.rs` computes for the game quad: aspect kept,
/// centred, and its position rounded down to whole pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Letterbox {
    /// The window in physical pixels.
    pub window: [u32; 2],
    /// The game picture in its own pixels.
    pub picture: [u32; 2],
    /// The game quad: x, y, width, height in window pixels.
    pub dst: [f32; 4],
}

impl Letterbox {
    /// Fits a `picture` into `window`, with the game's well-established
    /// arithmetic (see the module note).
    pub fn fit(picture: [u32; 2], window: [u32; 2]) -> Self {
        let (pw, ph) = (picture[0].max(1) as f32, picture[1].max(1) as f32);
        let (width, height) = (window[0].max(1) as f32, window[1].max(1) as f32);

        // The picture's place: the smaller scale, centred, position floored.
        // This is the existing present path, kept bit for bit.
        let scale = (width / pw).min(height / ph);
        let (dw, dh) = (pw * scale, ph * scale);
        let dst = [
            ((width - dw) / 2.0).floor(),
            ((height - dh) / 2.0).floor(),
            dw,
            dh,
        ];

        Self {
            window: [window[0].max(1), window[1].max(1)],
            picture: [picture[0].max(1), picture[1].max(1)],
            dst,
        }
    }

    /// Whether the window shows any bar at all.
    ///
    /// A leftover narrower than half a pixel has no pixel centre of its own
    /// (the game quad covers the sample), so it is not a bar. This is what
    /// keeps an exactly matching window (or a same-aspect resize) from paying
    /// for a pass nobody can see.
    pub fn has_bars(&self) -> bool {
        let (width, height) = (self.window[0] as f32, self.window[1] as f32);
        let [x, y, w, h] = self.dst;
        x > 0.0 || y > 0.0 || x + w < width - 0.5 || y + h < height - 0.5
    }

    /// The four bar rectangles in window pixels, in the order top, bottom,
    /// left, right. A zero area means that side has no bar.
    ///
    /// The bars are the part of the window outside the game quad, as the glow
    /// covers it. They are reported unrounded because that is what the
    /// picture's edges are; a scissor would round them.
    pub fn bars(&self) -> [[f32; 4]; 4] {
        let (width, height) = (self.window[0] as f32, self.window[1] as f32);
        let [x, y, w, h] = self.dst;
        [
            [0.0, 0.0, width, y.max(0.0)],
            [0.0, y + h, width, (height - (y + h)).max(0.0)],
            [0.0, 0.0, x.max(0.0), height],
            [x + w, 0.0, (width - (x + w)).max(0.0), height],
        ]
    }

    /// The thickness of the bar on the side a pixel at (`x`, `y`) is in, for
    /// the axis that pixel is really outside of: (distance, depth), in window
    /// pixels. Both are zero inside the picture.
    ///
    /// The glow uses the axis with the larger distance, because a picture that
    /// keeps its aspect can only have one pair of bars: the sides are never
    /// both pillarboxed and letterboxed.
    pub fn outside(&self, x: f32, y: f32) -> (f32, f32) {
        let (width, height) = (self.window[0] as f32, self.window[1] as f32);
        let [left, top, w, h] = self.dst;
        let (right, bottom) = (left + w, top + h);
        let across = if x < left {
            (left - x, left)
        } else if x > right {
            (x - right, width - right)
        } else {
            (0.0, 0.0)
        };
        let down = if y < top {
            (top - y, top)
        } else if y > bottom {
            (y - bottom, height - bottom)
        } else {
            (0.0, 0.0)
        };
        if across.0 >= down.0 { across } else { down }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.001
    }

    #[test]
    fn a_four_by_three_picture_pillarboxes_on_a_wide_window() {
        let layout = Letterbox::fit([640, 480], [1920, 1080]);
        assert!(close(layout.dst[0], 240.0), "{:?}", layout.dst);
        assert!(close(layout.dst[1], 0.0), "{:?}", layout.dst);
        assert!(close(layout.dst[2], 1440.0), "{:?}", layout.dst);
        assert!(close(layout.dst[3], 1080.0), "{:?}", layout.dst);
        assert!(layout.has_bars());
        let bars = layout.bars();
        assert_eq!(bars[0][3], 0.0, "no top bar");
        assert_eq!(bars[1][3], 0.0, "no bottom bar");
        assert!(close(bars[2][2], 240.0), "{:?}", bars[2]);
        assert!(close(bars[3][0], 1680.0), "{:?}", bars[3]);
        assert!(close(bars[3][2], 240.0), "{:?}", bars[3]);
    }

    #[test]
    fn a_sixteen_by_nine_picture_letterboxes_on_a_tall_window() {
        // 1280x720 on a 1080x2404 phone: the picture fills the width.
        let layout = Letterbox::fit([1280, 720], [1080, 2404]);
        assert!(close(layout.dst[0], 0.0), "{:?}", layout.dst);
        assert!(close(layout.dst[2], 1080.0), "{:?}", layout.dst);
        assert!(close(layout.dst[3], 607.5), "{:?}", layout.dst);
        // Centred and floored: (2404 - 607.5) / 2 = 898.25 -> 898.
        assert!(close(layout.dst[1], 898.0), "{:?}", layout.dst);
        assert!(layout.has_bars());
        let bars = layout.bars();
        assert!(close(bars[0][3], 898.0), "{:?}", bars[0]);
        assert!(close(bars[1][1], 1505.5), "{:?}", bars[1]);
        assert!(close(bars[1][3], 898.5), "{:?}", bars[1]);
        assert_eq!(bars[2][2], 0.0, "no left bar");
        assert_eq!(bars[3][2], 0.0, "no right bar");
    }

    #[test]
    fn an_exactly_matching_window_has_no_bars() {
        let layout = Letterbox::fit([640, 480], [640, 480]);
        assert_eq!(layout.dst, [0.0, 0.0, 640.0, 480.0]);
        assert!(!layout.has_bars());
        for bar in layout.bars() {
            assert!(
                bar[2] <= 0.0 || bar[3] <= 0.0,
                "no bar may have area: {bar:?}"
            );
        }
    }

    #[test]
    fn a_sub_half_pixel_leftover_is_not_a_bar() {
        // 640x480 in 1003x752: the picture is 1002.667 pixels wide, so the
        // 0.333 px strip on the right has no pixel centre to fill.
        let layout = Letterbox::fit([640, 480], [1003, 752]);
        assert!(close(layout.dst[2], 1002.6667), "{:?}", layout.dst);
        assert!(close(layout.dst[3], 752.0), "{:?}", layout.dst);
        assert!(!layout.has_bars(), "{:?}", layout.dst);
    }

    #[test]
    fn a_zero_sized_input_is_raised_to_one_pixel() {
        let layout = Letterbox::fit([0, 0], [0, 0]);
        assert_eq!(layout.picture, [1, 1]);
        assert_eq!(layout.window, [1, 1]);
        assert!(!layout.has_bars());
    }

    #[test]
    fn the_bars_depth_is_the_pictures_distance_to_the_window_border() {
        // 640x480 on 1920x1080: 240 pixels of bar on each side, and the
        // pixels inside the picture are not outside it at all.
        let layout = Letterbox::fit([640, 480], [1920, 1080]);
        assert_eq!(layout.outside(240.0, 500.0), (0.0, 0.0), "the left edge");
        assert_eq!(layout.outside(0.0, 500.0), (240.0, 240.0), "the border");
        assert_eq!(layout.outside(120.0, 500.0), (120.0, 240.0), "half way");
        assert_eq!(layout.outside(1679.0, 500.0), (0.0, 0.0), "the right edge");
        assert_eq!(layout.outside(1920.0, 500.0), (240.0, 240.0), "the border");

        // 1280x720 on 1080x2404: the bars are above and below, and the deeper
        // one is the bottom (898 above, 898.5 below because of the flooring).
        let layout = Letterbox::fit([1280, 720], [1080, 2404]);
        assert_eq!(layout.outside(500.0, 0.0), (898.0, 898.0), "the top");
        // The last row of the window is 897.5 pixels below the picture's
        // bottom edge (which is at 1505.5) and the bar is 898.5 thick.
        assert_eq!(layout.outside(500.0, 2403.0), (897.5, 898.5), "the bottom");
        assert_eq!(layout.outside(0.0, 1200.0), (0.0, 0.0), "no side bar");
    }

    #[test]
    fn the_glow_fades_from_the_pictures_edge_to_the_window_border() {
        assert_eq!(fade(0.0, 240.0), 1.0, "the picture's edge is the lightest");
        assert_eq!(fade(240.0, 240.0), 0.0, "the border is black");
        assert_eq!(fade(120.0, 240.0), 0.25, "a quarter of the way out");
        assert!(
            fade(30.0, 240.0) > fade(60.0, 240.0),
            "the fade must only go down"
        );
        // A pixel inside the picture, or a bar with no depth, is not faded.
        assert_eq!(fade(0.0, 0.0), 1.0);
        assert_eq!(fade(-4.0, 240.0), 1.0);
        assert_eq!(fade(300.0, 240.0), 0.0, "past the border is still black");
    }
}
