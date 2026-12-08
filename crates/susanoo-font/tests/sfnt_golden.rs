//! The bundled fonts' names and ppem values, checked against output captured
//! from the deleted FreeType reference harness (the `font.cpp` logic on
//! FreeType 2.14.3). The golden file is the fixed reference now; see
//! `tests/reference/README.md`.

use std::fmt::Write as _;
use std::path::Path;

use susanoo_font::{family_style, sfnt_names, windows_ppem};

/// The heights the harness asks for, in its order.
fn heights() -> Vec<i32> {
    let mut heights = vec![-65536, -65535, -100000, i32::MIN];
    heights.extend(-40..=96);
    heights.extend([
        97, 100, 128, 200, 255, 256, 500, 1000, 1024, 4096, 16384, 65535, 65536, 100000, 2147483647,
    ]);
    heights
}

/// The record format of the reference harness and `examples/sfnt_dump.rs`.
fn dump(path: &str, bytes: &[u8]) -> Vec<String> {
    fn hex(bytes: &[u8]) -> String {
        if bytes.is_empty() {
            return "-".to_owned();
        }
        let mut out = String::new();
        for byte in bytes {
            write!(out, "{byte:02x}").expect("writing to a String cannot fail");
        }
        out
    }
    let mut lines = vec![format!("font {path}")];
    let Some((family, style)) = family_style(bytes) else {
        lines.push(
            if sfnt_names(bytes).is_none() {
                "notsfnt"
            } else {
                "openfail"
            }
            .to_owned(),
        );
        return lines;
    };
    let mut names = sfnt_names(bytes).unwrap_or_default();
    names.sort_by_key(|entry| entry.key);
    for entry in &names {
        lines.push(format!(
            "name {} {} {}",
            entry.key,
            hex(&entry.family),
            hex(&entry.subfamily)
        ));
    }
    lines.push(format!("family {} {}", hex(&family), hex(&style)));
    for height in heights() {
        lines.push(format!("ppem {height} {}", windows_ppem(bytes, height)));
    }
    lines
}

#[test]
fn bundled_fonts_match_the_freetype_reference() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../..");
    let golden = std::fs::read_to_string(manifest.join("tests/reference/golden/bundled.txt"))
        .expect("the golden file is in the source tree");

    let mut expected: Vec<Vec<String>> = Vec::new();
    for line in golden.lines() {
        if let Some(path) = line.strip_prefix("font ") {
            expected.push(vec![line.to_owned()]);
            let _ = path;
        } else if let Some(block) = expected.last_mut() {
            block.push(line.to_owned());
        }
    }
    assert_eq!(expected.len(), 2, "liberation.ttf and wqymicrohei.ttf");

    for block in expected {
        let path = block[0].strip_prefix("font ").expect("a font line");
        let bytes = std::fs::read(root.join(path)).expect("the bundled font is in the tree");
        assert_eq!(dump(path, &bytes), block, "{path}");
    }
}
