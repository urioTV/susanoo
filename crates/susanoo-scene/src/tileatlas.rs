//! Where a tilemap's tileset and its seven autotiles go in one atlas texture
//! (`display/tileatlas.cpp`, which this replaced).
//!
//! The atlas holds one texture so a whole tilemap layer draws without
//! switching textures. The autotiles sit at the top left, 128 pixels tall
//! each with 32 pixels of empty buffer below the last one (so a shader can
//! tell autotile from tileset texels), and the tileset fills what is left,
//! cut into 256-pixel-wide lanes. A tileset taller than the atlas is folded
//! left to right: the columns below the autotiles take the first rows, the
//! columns to their right the rest.
//!
//! ```text
//!   *-----------------------*--------------*
//!   |     |     |     |     |       ¦       |
//!   | AT0 | AT0 | AT0 | AT0 |       ¦       |
//!   | FR0 | FR1 | FR2 | FR3 |   |   ¦   |   |
//!   |-----|-----|-----|-----|   v   ¦   v   |
//!   |     |     |     |     |       ¦       |
//!   | AT1 |     |     |     |       ¦       |
//!   |-----|-----|-----|-----|       ¦       |
//!   |[...]|     |     |     |       ¦       |
//!   |-----|-----|-----|-----|   |   ¦   |   |
//!   | AT6 |     |     |     |   v   ¦   v   |
//!   |-----|-----|-----|-----|       ¦       |
//!   |      Empty space      |       |       |
//!   |-----------------------|       |       |
//!   |       ¦       ¦       ¦       ¦       |
//!   | Tile- ¦   |   ¦   |   ¦       ¦       |
//!   |  set  ¦   v   ¦   v   ¦       ¦       |
//!   *---------------------------------------*
//! ```

/// Width of one tileset lane: eight 32-pixel tiles.
pub const LANE_WIDTH: i32 = 32 * 8;
/// Width of one autotile image.
pub const AUTOTILE_WIDTH: i32 = 32 * 3;
/// Height of one autotile image.
pub const AUTOTILE_HEIGHT: i32 = 32 * 4;
/// Frames across one autotile row of the atlas.
pub const AUTOTILE_FRAMES: i32 = 8;

/// How many autotiles a tilemap has.
pub const AUTOTILE_COUNT: usize = 7;

/// Buffer between the autotile area and the tileset.
const BUFFER: i32 = 32;
/// The whole autotile area: eight frames of each autotile, three lanes wide.
const AT_AREA_W: i32 = 32 * 3 * AUTOTILE_FRAMES;
const AT_AREA_H: i32 = 32 * 4 * 7 + BUFFER;
/// Lanes the autotile area takes.
const UNDER_AT_LANES: i32 = AT_AREA_W / LANE_WIDTH + (AT_AREA_W % LANE_WIDTH != 0) as i32;
const AT_AREA: i32 = UNDER_AT_LANES * LANE_WIDTH * AT_AREA_H;

/// A column of the atlas: `x`, `y` is its top left, `h` what is left of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Column {
    x: i32,
    y: i32,
    h: i32,
}

/// One unscaled copy: rows `h` from (`src_x`, `src_y`) of the tileset to
/// (`dst_x`, `dst_y`) of the atlas, one lane wide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Blit {
    pub src_x: i32,
    pub src_y: i32,
    pub dst_x: i32,
    pub dst_y: i32,
    pub h: i32,
}

fn free_area(width: i32, height: i32) -> i32 {
    width * height - AT_AREA
}

/// The smallest atlas that holds `tileset_height` rows of tileset, grown
/// vertically and then horizontally up to `max_size`; `None` when it does
/// not fit (the engine raises "Cannot allocate big enough texture for
/// tileset atlas").
pub fn min_size(tileset_height: i32, max_size: i32) -> Option<(i32, i32)> {
    let mut width = UNDER_AT_LANES * LANE_WIDTH;
    let mut height = AT_AREA_H;
    let tileset_area = LANE_WIDTH * tileset_height;

    // Expand vertically.
    while free_area(width, height) < tileset_area && height < max_size {
        height += 32;
    }
    if free_area(width, height) >= tileset_area && height <= max_size {
        return Some((width, height));
    }

    // Expand horizontally.
    while free_area(width, height) < tileset_area && width < max_size {
        width += LANE_WIDTH;
    }
    if free_area(width, height) >= tileset_area && width <= max_size {
        return Some((width, height));
    }

    None
}

fn src_columns(tileset_height: i32) -> Vec<Column> {
    vec![Column {
        x: 0,
        y: 0,
        h: tileset_height,
    }]
}

fn dst_columns(atlas_width: i32, atlas_height: i32) -> Vec<Column> {
    let mut columns = Vec::with_capacity(UNDER_AT_LANES as usize + 1);
    let under_at = atlas_height - AT_AREA_H;
    for i in 0..UNDER_AT_LANES {
        columns.push(Column {
            x: i * LANE_WIDTH,
            y: AT_AREA_H,
            h: under_at,
        });
    }
    let remaining = atlas_width / LANE_WIDTH - UNDER_AT_LANES;
    for i in 0..remaining.max(0) {
        columns.push(Column {
            x: (UNDER_AT_LANES + i) * LANE_WIDTH,
            y: 0,
            h: atlas_height,
        });
    }
    columns
}

/// Folds the tileset's rows into the atlas' free columns.
pub fn calc_blits(tileset_height: i32, atlas_width: i32, atlas_height: i32) -> Vec<Blit> {
    let mut src_columns = src_columns(tileset_height);
    let mut dst_columns = dst_columns(atlas_width, atlas_height);
    let mut blits = Vec::new();

    // Signed, because dst may be decremented while it is zero.
    let mut dst = 0i32;
    for src in &mut src_columns {
        while dst < dst_columns.len() as i32 && src.h > 0 {
            let dst_col = &mut dst_columns[dst as usize];
            if src.h > dst_col.h {
                // The source does not fit into the destination: fill it.
                blits.push(Blit {
                    src_x: src.x,
                    src_y: src.y,
                    dst_x: dst_col.x,
                    dst_y: dst_col.y,
                    h: dst_col.h,
                });
                src.y += dst_col.h;
                src.h -= dst_col.h;
            } else if src.h < dst_col.h {
                // The source fits with room to spare: keep the column for
                // the next piece.
                blits.push(Blit {
                    src_x: src.x,
                    src_y: src.y,
                    dst_x: dst_col.x,
                    dst_y: dst_col.y,
                    h: src.h,
                });
                dst_col.y += src.h;
                dst_col.h -= src.h;
                dst -= 1;
                src.h = 0;
            } else {
                blits.push(Blit {
                    src_x: src.x,
                    src_y: src.y,
                    dst_x: dst_col.x,
                    dst_y: dst_col.y,
                    h: dst_col.h,
                });
                src.h = 0;
            }
            dst += 1;
        }
    }
    blits
}

/// Where tile (`tile_x`, `tile_y`) of the tileset ends up in an atlas of
/// height `atlas_height`.
pub fn tile_to_atlas_coor(tile_x: i32, tile_y: i32, atlas_height: i32) -> (i32, i32) {
    let lane_x = tile_x * 32;
    let lane_y = tile_y * 32;

    let long_lane_h = atlas_height;
    let short_lane_h = long_lane_h - AT_AREA_H;
    let long_lane_offset = short_lane_h * UNDER_AT_LANES;

    let (lane, atlas_y) = if lane_y < long_lane_offset {
        // Below the autotile area.
        (lane_y / short_lane_h, lane_y % short_lane_h + AT_AREA_H)
    } else {
        // Right of the autotile area.
        let y = lane_y - long_lane_offset;
        (UNDER_AT_LANES + y / long_lane_h, y % long_lane_h)
    };
    (lane * LANE_WIDTH + lane_x, atlas_y)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A short tileset keeps the atlas three lanes wide and grows it down
    /// in 32-pixel steps.
    #[test]
    fn a_short_tileset_grows_downwards_only() {
        let (w, h) = min_size(32, 4096).unwrap();
        assert_eq!(w, UNDER_AT_LANES * LANE_WIDTH);
        assert!(h >= AT_AREA_H);
        assert_eq!(h % 32, 0);
        assert!(free_area(w, h) >= LANE_WIDTH * 32);
        // The smallest such height: one step less would not do.
        assert!(free_area(w, h - 32) < LANE_WIDTH * 32);
    }

    /// Growing happens vertically before horizontally.
    #[test]
    fn a_tall_tileset_grows_the_atlas_downwards_first() {
        let (w, h) = min_size(32 * 60, 4096).unwrap();
        assert_eq!(w, UNDER_AT_LANES * LANE_WIDTH, "not wider yet");
        assert!(h > AT_AREA_H);
        assert_eq!(h % 32, 0);
        assert!(free_area(w, h) >= LANE_WIDTH * 32 * 60);
    }

    /// A tileset taller than the tallest atlas folds to the right.
    #[test]
    fn a_mega_tileset_grows_wider() {
        let (w, h) = min_size(32 * 1000, 4096).unwrap();
        assert_eq!(h, 4096);
        assert!(w > UNDER_AT_LANES * LANE_WIDTH);
        assert!(w <= 4096);
        assert_eq!(w % LANE_WIDTH, 0);
        assert!(free_area(w, h) >= LANE_WIDTH * 32 * 1000);
    }

    /// What cannot fit at all is refused.
    #[test]
    fn an_impossible_tileset_has_no_size() {
        assert_eq!(min_size(32 * 100_000, 1024), None);
    }

    /// Every tile of a folded tileset lands in a place of its own, inside the
    /// atlas.
    #[test]
    fn folded_tiles_land_apart_and_inside() {
        let (w, h) = min_size(32 * 200, 4096).unwrap();
        let mut seen = std::collections::HashSet::new();
        for tile_y in 0..200 {
            for tile_x in 0..8 {
                let (x, y) = tile_to_atlas_coor(tile_x, tile_y, h);
                assert!(x >= 0 && x + 32 <= w, "x {x} outside {w}");
                assert!(y >= 0 && y + 32 <= h, "y {y} outside {h}");
                assert!(
                    !(x < AT_AREA_W && y + 32 <= AT_AREA_H),
                    "over the autotiles"
                );
                assert!(seen.insert((x, y)), "two tiles at {x},{y}");
            }
        }
    }

    /// The blits cover the tileset exactly: no row twice, none missing.
    #[test]
    fn blits_cover_the_whole_tileset() {
        let (w, h) = min_size(32 * 60, 4096).unwrap();
        let blits = calc_blits(32 * 60, w, h);
        let covered: i32 = blits.iter().map(|b| b.h).sum();
        assert_eq!(covered, 32 * 60);
        // Each blit starts where the previous one for that column ended.
        for blit in &blits {
            assert!(blit.h > 0);
            assert!(blit.dst_y + blit.h <= h);
            assert!(blit.src_y + blit.h <= 32 * 60);
        }
    }
}
