//! The pure lookup rules of the engine's font registry.
//!
//! Ported from `runtime/mkxp-z/src/display/font.cpp`: `SharedFontState`'s
//! per-family file sets, the name fallback of `pickExistingFontName`, the
//! pixel-size arithmetic of `getFont`, `Config::fontIsSolid`, and the statics
//! `Font::initDefaults` sets. Nothing here does I/O or keeps state; the
//! stateful host decides what to open and cache, and asks these functions
//! what the engine would have decided.

/// The candidate files for one family, as font.cpp's `FontSet` holds them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FontSet {
    /// The file whose plain name style is "Regular".
    pub regular: String,
    /// The file whose plain name style is anything else.
    pub other: String,
    /// The file whose SFNT name record style is "Regular".
    pub sfnt_regular: String,
    /// The file whose SFNT name record style is anything else.
    pub sfnt_other: String,
}

impl FontSet {
    /// The file to use: SFNT "Regular", SFNT other, plain "Regular", plain other
    /// (font.cpp's `operator->`). Empty when the family has no file.
    pub fn chosen(&self) -> &str {
        if !self.sfnt_regular.is_empty() {
            &self.sfnt_regular
        } else if !self.sfnt_other.is_empty() {
            &self.sfnt_other
        } else if !self.regular.is_empty() {
            &self.regular
        } else {
            &self.other
        }
    }

    /// True when no file at all (font.cpp's `req->empty()`).
    pub fn is_empty(&self) -> bool {
        self.chosen().is_empty()
    }

    /// Records `filename` for `style` as `initFontSetCB` does for the plain
    /// names: "Regular" fills `regular` once, any other style fills `other` once.
    pub fn add(&mut self, style: &str, filename: &str) {
        if style == "Regular" {
            if self.regular.is_empty() {
                self.regular = filename.to_owned();
            }
        } else if self.other.is_empty() {
            self.other = filename.to_owned();
        }
    }

    /// The same for the SFNT name records (`sfnt_regular` / `sfnt_other`).
    pub fn add_sfnt(&mut self, style: &str, filename: &str) {
        if style == "Regular" {
            if self.sfnt_regular.is_empty() {
                self.sfnt_regular = filename.to_owned();
            }
        } else if self.sfnt_other.is_empty() {
            self.sfnt_other = filename.to_owned();
        }
    }
}

/// Lowercases for lookup, as the engine does with std::tolower on bytes.
///
/// Only ASCII letters change; non-ASCII bytes pass through unchanged, so there
/// is no Unicode case folding.
pub fn lowercase(name: &str) -> String {
    name.to_ascii_lowercase()
}

/// What `pickExistingFontName` decided.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Picked {
    /// The new name, when it differs from the one passed in.
    pub name: Option<String>,
    /// Names that were not present, in order, for the engine's log lines.
    pub missing: Vec<String>,
}

/// font.cpp's `pickExistingFontName`: the first name in `names` the registry
/// has a file for. `current` is the name the object already has; a result equal
/// to it is reported as `name: None`. When no name is present the result is the
/// empty name, unless `current` is already empty.
pub fn pick_existing_name(
    names: &[String],
    current: &str,
    present: impl Fn(&str) -> bool,
) -> Picked {
    let mut missing = Vec::new();
    for name in names {
        if present(name) {
            let changed = if name == current {
                None
            } else {
                Some(name.clone())
            };
            return Picked {
                name: changed,
                missing,
            };
        }
        missing.push(name.clone());
    }
    let name = if current.is_empty() {
        None
    } else {
        Some(String::new())
    };
    Picked { name, missing }
}

/// Scales a float the way the C++ does: `(int)(value * scale)`, truncating
/// toward zero.
fn scaled(value: i32, scale: f32) -> i32 {
    (value as f32 * scale) as i32
}

/// The pixels per em `SharedFontState::getFont` stores for a pixel size.
/// `windows_ppem` is 0 for a font that is not scalable: then the size itself is
/// scaled and floored at 5, otherwise the Windows ppem is scaled and floored at 1.
pub fn ppem_for_size(windows_ppem: i32, size: i32, scale: f32) -> i32 {
    if windows_ppem != 0 {
        scaled(windows_ppem, scale).max(1)
    } else {
        scaled(size, scale).max(5)
    }
}

/// A ppem with the hires multiplier applied: `max(ppem * mult, 1)`.
pub fn with_hires(ppem: i32, hires_mult: f32) -> i32 {
    scaled(ppem, hires_mult).max(1)
}

/// `Config::fontIsSolid`: the name is in the configured list, compared exactly.
pub fn is_solid(name: &str, solid: &[String]) -> bool {
    solid.iter().any(|solid_name| solid_name == name)
}

/// The statics `Font::initDefaults` sets for an RGSS version (1, 2, 3; anything
/// else is 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Defaults {
    /// `initialDefaultNames`, in order.
    pub names: Vec<String>,
    /// `defaultSize` (22 stays as 22 for version 1).
    pub size: i32,
    /// `defaultOutline` (`rgssVer >= 3`).
    pub outline: bool,
    /// `defaultShadow` (version 2 only).
    pub shadow: bool,
}

/// font.cpp's `Font::initDefaults`, including "Arial" for version 1,
/// "UmePlus Gothic"/"MS Gothic"/"Courier New" and size 20 for version 2,
/// "VL Gothic" and size 24 for version 3.
pub fn init_defaults(rgss_ver: i32) -> Defaults {
    let (names, size): (&[&str], i32) = match rgss_ver {
        1 => (&["Arial"], 22),
        2 => (&["UmePlus Gothic", "MS Gothic", "Courier New"], 20),
        _ => (&["VL Gothic"], 24),
    };
    Defaults {
        names: names.iter().map(|name| (*name).to_owned()).collect(),
        size,
        outline: rgss_ver >= 3,
        shadow: rgss_ver == 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    fn set(regular: &str, other: &str, sfnt_regular: &str, sfnt_other: &str) -> FontSet {
        FontSet {
            regular: regular.into(),
            other: other.into(),
            sfnt_regular: sfnt_regular.into(),
            sfnt_other: sfnt_other.into(),
        }
    }

    #[test]
    fn chosen_prefers_sfnt_regular() {
        assert_eq!(set("r", "o", "sr", "so").chosen(), "sr");
    }

    #[test]
    fn chosen_falls_back_to_sfnt_other() {
        assert_eq!(set("r", "o", "", "so").chosen(), "so");
    }

    #[test]
    fn chosen_falls_back_to_plain_regular() {
        assert_eq!(set("r", "o", "", "").chosen(), "r");
    }

    #[test]
    fn chosen_falls_back_to_plain_other_and_empty() {
        assert_eq!(set("", "o", "", "").chosen(), "o");
        assert_eq!(FontSet::default().chosen(), "");
    }

    #[test]
    fn is_empty_only_without_any_file() {
        assert!(FontSet::default().is_empty());
        assert!(!set("", "", "", "x").is_empty());
        assert!(!set("", "x", "", "").is_empty());
    }

    #[test]
    fn add_fills_regular_once() {
        let mut fs = FontSet::default();
        fs.add("Regular", "a.ttf");
        fs.add("Regular", "b.ttf");
        assert_eq!(fs.regular, "a.ttf");
        assert_eq!(fs.other, "");
    }

    #[test]
    fn add_fills_other_once_for_any_other_style() {
        let mut fs = FontSet::default();
        fs.add("Bold", "b.ttf");
        fs.add("Italic", "i.ttf");
        fs.add("regular", "lower.ttf");
        assert_eq!(fs.other, "b.ttf");
        assert_eq!(fs.regular, "");
        assert_eq!(fs.sfnt_other, "");
    }

    #[test]
    fn add_sfnt_fills_only_sfnt_slots() {
        let mut fs = FontSet::default();
        fs.add_sfnt("Regular", "r.ttf");
        fs.add_sfnt("Regular", "r2.ttf");
        fs.add_sfnt("Bold", "b.ttf");
        fs.add_sfnt("Bold", "b2.ttf");
        assert_eq!(fs.sfnt_regular, "r.ttf");
        assert_eq!(fs.sfnt_other, "b.ttf");
        assert_eq!(fs.regular, "");
        assert_eq!(fs.other, "");
    }

    #[test]
    fn lowercase_folds_ascii_only() {
        assert_eq!(lowercase("Courier New"), "courier new");
        assert_eq!(lowercase("VL GOTHIC"), "vl gothic");
    }

    #[test]
    fn lowercase_passes_non_ascii_bytes_through() {
        assert_eq!(lowercase("ÁRIAL Ü"), "Árial Ü");
        assert_eq!(lowercase("ñ"), "ñ");
    }

    #[test]
    fn pick_takes_first_present_name() {
        let list = names(&["Missing", "Arial", "Courier"]);
        let picked = pick_existing_name(&list, "", |n| n != "Missing");
        assert_eq!(picked.name, Some("Arial".to_owned()));
        assert_eq!(picked.missing, vec!["Missing".to_owned()]);
    }

    #[test]
    fn pick_unchanged_current_reports_no_name() {
        let list = names(&["Arial", "Courier"]);
        let picked = pick_existing_name(&list, "Arial", |_| true);
        assert_eq!(picked.name, None);
        assert!(picked.missing.is_empty());
    }

    #[test]
    fn pick_all_missing_with_empty_current_keeps_it() {
        let list = names(&["A", "B"]);
        let picked = pick_existing_name(&list, "", |_| false);
        assert_eq!(picked.name, None);
        assert_eq!(picked.missing, names(&["A", "B"]));
    }

    #[test]
    fn pick_all_missing_with_current_clears_it() {
        let list = names(&["A", "B"]);
        let picked = pick_existing_name(&list, "Old", |_| false);
        assert_eq!(picked.name, Some(String::new()));
        assert_eq!(picked.missing, names(&["A", "B"]));
    }

    #[test]
    fn pick_empty_list_behaves_like_all_missing() {
        assert_eq!(pick_existing_name(&[], "", |_| true).name, None);
        assert_eq!(
            pick_existing_name(&[], "Old", |_| true).name,
            Some(String::new())
        );
    }

    #[test]
    fn ppem_scalable_uses_windows_ppem_floored_at_one() {
        assert_eq!(ppem_for_size(20, 99, 1.0), 20);
        assert_eq!(ppem_for_size(1, 99, 0.1), 1);
        assert_eq!(ppem_for_size(3, 99, 0.5), 1);
    }

    #[test]
    fn ppem_not_scalable_uses_size_floored_at_five() {
        assert_eq!(ppem_for_size(0, 24, 1.0), 24);
        assert_eq!(ppem_for_size(0, 2, 1.0), 5);
        assert_eq!(ppem_for_size(0, 10, 0.2), 5);
    }

    #[test]
    fn ppem_truncates_fractional_scale() {
        // 22 * 1.5 = 33.0 exactly; 21 * 1.5 = 31.5 truncates to 31.
        assert_eq!(ppem_for_size(0, 21, 1.5), 31);
        // 10 * 1.25 = 12.5 truncates to 12, not rounds to 13.
        assert_eq!(ppem_for_size(12, 99, 1.0), 12);
        assert_eq!(ppem_for_size(10, 99, 1.25), 12);
    }

    #[test]
    fn hires_multiplies_and_floors_at_one() {
        assert_eq!(with_hires(22, 2.0), 44);
        assert_eq!(with_hires(5, 1.5), 7);
        assert_eq!(with_hires(1, 0.5), 1);
        assert_eq!(with_hires(3, 0.0), 1);
    }

    #[test]
    fn solid_matches_exact_names_only() {
        let solid = names(&["Arial", "VL Gothic"]);
        assert!(is_solid("Arial", &solid));
        assert!(!is_solid("arial", &solid));
        assert!(!is_solid("Arial ", &solid));
        assert!(!is_solid("Arial", &[]));
    }

    #[test]
    fn defaults_for_version_one() {
        let d = init_defaults(1);
        assert_eq!(d.names, names(&["Arial"]));
        assert_eq!(d.size, 22);
        assert!(!d.outline);
        assert!(!d.shadow);
    }

    #[test]
    fn defaults_for_version_two() {
        let d = init_defaults(2);
        assert_eq!(
            d.names,
            names(&["UmePlus Gothic", "MS Gothic", "Courier New"])
        );
        assert_eq!(d.size, 20);
        assert!(!d.outline);
        assert!(d.shadow);
    }

    #[test]
    fn defaults_for_version_three() {
        let d = init_defaults(3);
        assert_eq!(d.names, names(&["VL Gothic"]));
        assert_eq!(d.size, 24);
        assert!(d.outline);
        assert!(!d.shadow);
    }

    #[test]
    fn defaults_for_unknown_version_match_three() {
        // Names and size fall through to version 3; outline and shadow test the
        // raw version, as font.cpp does (`rgssVer >= 3`, `rgssVer == 2`).
        for version in [0, 4, -1] {
            let d = init_defaults(version);
            assert_eq!(d.names, init_defaults(3).names);
            assert_eq!(d.size, 24);
            assert_eq!(d.outline, version >= 3);
            assert!(!d.shadow);
        }
    }
}
