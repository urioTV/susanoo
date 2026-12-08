//! Rectangle regions: the "tainted" area of an engine bitmap.
//!
//! mkxp-z remembers which parts of a bitmap are not fully transparent, so that
//! a blit onto a cleared part can skip blending. It kept that set in a pixman
//! region; this is the same idea in Rust, behind the host ABI
//! (`MkxpzHostRegion`).
//!
//! A region is a list of horizontal bands, top to bottom. Each band covers
//! `y1..y2` and holds sorted, disjoint `x1..x2` spans. Neighbouring spans that
//! touch are merged and neighbouring bands with the same spans are merged, as
//! pixman does, so a region drawn one pixel at a time stays small. All
//! coordinates are half-open.

/// One band: rows `y1..y2`, covered by `spans`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Band {
    y1: i32,
    y2: i32,
    spans: Vec<(i32, i32)>,
}

/// A set of pixels made of rectangles.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Region {
    bands: Vec<Band>,
}

/// A rectangle as `x1, y1, x2, y2` (half-open), or `None` when it is empty.
fn rect_box(x: i32, y: i32, w: i32, h: i32) -> Option<(i32, i32, i32, i32)> {
    if w <= 0 || h <= 0 {
        return None;
    }
    Some((x, y, x.saturating_add(w), y.saturating_add(h)))
}

impl Region {
    /// An empty region.
    pub fn new() -> Self {
        Self::default()
    }

    /// A region holding one rectangle (empty when `w` or `h` is not positive).
    pub fn from_rect(x: i32, y: i32, w: i32, h: i32) -> Self {
        let Some((x1, y1, x2, y2)) = rect_box(x, y, w, h) else {
            return Self::new();
        };
        Self {
            bands: vec![Band {
                y1,
                y2,
                spans: vec![(x1, x2)],
            }],
        }
    }

    /// Whether the region covers no pixel.
    pub fn is_empty(&self) -> bool {
        self.bands.is_empty()
    }

    /// Forgets every pixel.
    pub fn clear(&mut self) {
        self.bands.clear();
    }

    /// Adds a rectangle (`pixman_region_union_rect`). An empty rectangle
    /// changes nothing.
    pub fn union_rect(&mut self, x: i32, y: i32, w: i32, h: i32) {
        let other = Self::from_rect(x, y, w, h);
        if other.is_empty() {
            return;
        }
        *self = combine(self, &other, |a, b| a || b);
    }

    /// `minuend` without the pixels of `self` (`pixman_region_subtract`).
    pub fn subtracted_from(&self, minuend: &Region) -> Region {
        combine(minuend, self, |a, b| a && !b)
    }

    /// Whether the region shares at least one pixel with the box
    /// `x1..x2, y1..y2` (`pixman_region_contains_rectangle` != OUT).
    ///
    /// A box with no area counts as touching when it lies within the region's
    /// bounds, as pixman's answer for it is IN or PART: callers then take the
    /// careful path.
    pub fn touches(&self, x1: i32, y1: i32, x2: i32, y2: i32) -> bool {
        let (Some(first), Some(last)) = (self.bands.first(), self.bands.last()) else {
            return false;
        };
        let left = self
            .bands
            .iter()
            .filter_map(|b| b.spans.first())
            .map(|s| s.0)
            .min();
        let right = self
            .bands
            .iter()
            .filter_map(|b| b.spans.last())
            .map(|s| s.1)
            .max();
        let (Some(left), Some(right)) = (left, right) else {
            return false;
        };
        // pixman's EXTENTCHECK: strict overlap with the bounding box.
        if !(right > x1 && left < x2 && last.y2 > y1 && first.y1 < y2) {
            return false;
        }
        if x1 >= x2 || y1 >= y2 {
            return true;
        }
        self.bands
            .iter()
            .filter(|band| band.y2 > y1 && band.y1 < y2)
            .any(|band| band.spans.iter().any(|&(a, b)| b > x1 && a < x2))
    }

    /// The rectangles of the region, band by band (for tests and debugging).
    pub fn rects(&self) -> Vec<(i32, i32, i32, i32)> {
        self.bands
            .iter()
            .flat_map(|band| {
                band.spans
                    .iter()
                    .map(|&(x1, x2)| (x1, band.y1, x2, band.y2))
            })
            .collect()
    }
}

/// The spans of `region` at row band `y1..y2`, which must not straddle a band
/// edge of `region`.
fn spans_at(region: &Region, y: i32) -> &[(i32, i32)] {
    region
        .bands
        .iter()
        .find(|band| band.y1 <= y && y < band.y2)
        .map_or(&[], |band| band.spans.as_slice())
}

/// Combines two span lists with `keep(in_a, in_b)`.
fn combine_spans(
    a: &[(i32, i32)],
    b: &[(i32, i32)],
    keep: impl Fn(bool, bool) -> bool,
) -> Vec<(i32, i32)> {
    let mut edges: Vec<i32> = a.iter().chain(b).flat_map(|&(x1, x2)| [x1, x2]).collect();
    edges.sort_unstable();
    edges.dedup();
    let inside = |spans: &[(i32, i32)], x: i32| spans.iter().any(|&(x1, x2)| x1 <= x && x < x2);

    let mut out: Vec<(i32, i32)> = Vec::new();
    for pair in edges.windows(2) {
        let (x1, x2) = (pair[0], pair[1]);
        if !keep(inside(a, x1), inside(b, x1)) {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.1 == x1 => last.1 = x2,
            _ => out.push((x1, x2)),
        }
    }
    out
}

/// Combines two regions band by band with `keep(in_a, in_b)`.
fn combine(a: &Region, b: &Region, keep: impl Fn(bool, bool) -> bool + Copy) -> Region {
    let mut edges: Vec<i32> = a
        .bands
        .iter()
        .chain(&b.bands)
        .flat_map(|band| [band.y1, band.y2])
        .collect();
    edges.sort_unstable();
    edges.dedup();

    let mut out = Region::new();
    for pair in edges.windows(2) {
        let (y1, y2) = (pair[0], pair[1]);
        let spans = combine_spans(spans_at(a, y1), spans_at(b, y1), keep);
        if spans.is_empty() {
            continue;
        }
        match out.bands.last_mut() {
            // Coalesce: the band below continues the one above.
            Some(last) if last.y2 == y1 && last.spans == spans => last.y2 = y2,
            _ => out.bands.push(Band { y1, y2, spans }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pixel-by-pixel model of a region, for checking against.
    fn pixels(region: &Region, size: i32) -> Vec<bool> {
        let mut out = vec![false; (size * size) as usize];
        for (x1, y1, x2, y2) in region.rects() {
            for y in y1.max(0)..y2.min(size) {
                for x in x1.max(0)..x2.min(size) {
                    out[(y * size + x) as usize] = true;
                }
            }
        }
        out
    }

    #[test]
    fn an_empty_region_touches_nothing() {
        let region = Region::new();
        assert!(region.is_empty());
        assert!(!region.touches(0, 0, 10, 10));
        let mut region = Region::new();
        region.union_rect(5, 5, 0, 3);
        region.union_rect(5, 5, 3, -1);
        assert!(region.is_empty(), "empty rectangles add nothing");
    }

    #[test]
    fn touching_needs_a_shared_pixel_not_an_edge() {
        let region = Region::from_rect(10, 10, 5, 5);
        assert!(region.touches(12, 12, 13, 13));
        assert!(region.touches(0, 0, 11, 11));
        assert!(
            !region.touches(0, 0, 10, 10),
            "corner contact is not a pixel"
        );
        assert!(
            !region.touches(15, 10, 20, 15),
            "edge contact is not a pixel"
        );
        assert!(!region.touches(0, 15, 100, 20));
    }

    #[test]
    fn a_hole_in_the_bounds_is_not_touched() {
        // An L shape: the box at its inside corner is within the bounds only.
        let mut region = Region::from_rect(0, 0, 10, 2);
        region.union_rect(0, 0, 2, 10);
        assert!(!region.touches(5, 5, 8, 8));
        assert!(region.touches(1, 5, 3, 6));
    }

    #[test]
    fn single_pixels_coalesce_into_one_rectangle() {
        let mut region = Region::new();
        for y in 0..20 {
            for x in 0..30 {
                region.union_rect(x, y, 1, 1);
            }
        }
        assert_eq!(region.rects(), vec![(0, 0, 30, 20)]);
    }

    #[test]
    fn subtract_matches_pixman_argument_order() {
        // pixman_region_subtract(dest, minuend, subtrahend): what the engine
        // calls as subtract(&tainted, &rect, &tainted) leaves rect - tainted.
        let tainted = Region::from_rect(0, 0, 10, 10);
        let rect = Region::from_rect(5, 0, 10, 10);
        let result = tainted.subtracted_from(&rect);
        assert_eq!(result.rects(), vec![(10, 0, 15, 10)]);
    }

    #[test]
    fn random_operations_agree_with_a_pixel_model() {
        // A small deterministic generator, so the test needs no dependency.
        let mut seed: u64 = 0x5eed;
        let mut next = |n: i32| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) % n as u64) as i32
        };
        const SIZE: i32 = 24;
        let mut region = Region::new();
        let mut model = vec![false; (SIZE * SIZE) as usize];
        for _ in 0..400 {
            let (x, y, w, h) = (next(SIZE), next(SIZE), next(10) - 1, next(10) - 1);
            if next(3) == 0 {
                // rect - region, as the engine's subtract does.
                let rect = Region::from_rect(x, y, w, h);
                region = region.subtracted_from(&rect);
                let rect_px = pixels(&rect, SIZE);
                for i in 0..model.len() {
                    model[i] = rect_px[i] && !model[i];
                }
            } else {
                region.union_rect(x, y, w, h);
                for px in pixels(&Region::from_rect(x, y, w, h), SIZE)
                    .iter()
                    .enumerate()
                    .filter(|p| *p.1)
                {
                    model[px.0] = true;
                }
            }
            assert_eq!(pixels(&region, SIZE), model);
            // Bands stay canonical: no empty band, no two equal neighbours.
            for pair in region.bands.windows(2) {
                assert!(pair[0].y2 <= pair[1].y1);
                assert!(!(pair[0].y2 == pair[1].y1 && pair[0].spans == pair[1].spans));
            }
            let (bx, by, bw, bh) = (next(SIZE), next(SIZE), next(6) + 1, next(6) + 1);
            let any = (by..(by + bh).min(SIZE))
                .any(|yy| (bx..(bx + bw).min(SIZE)).any(|xx| model[(yy * SIZE + xx) as usize]));
            assert_eq!(region.touches(bx, by, bx + bw, by + bh), any);
        }
    }
}
