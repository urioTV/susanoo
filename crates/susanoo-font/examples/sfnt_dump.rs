//! Prints what `tests/reference/ref.cpp` prints, for the same font files, so
//! the two outputs can be diffed. Usage: `sfnt_dump <font-file>...`.

use std::fmt::Write as _;

/// The heights `ref.cpp` asks for, in the same order.
fn heights() -> Vec<i32> {
    let mut heights = vec![-65536, -65535, -100000, i32::MIN];
    heights.extend(-40..=96);
    heights.extend([
        97, 100, 128, 200, 255, 256, 500, 1000, 1024, 4096, 16384, 65535, 65536, 100000, 2147483647,
    ]);
    heights
}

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

fn main() {
    let mut out = String::new();
    for path in std::env::args().skip(1) {
        writeln!(out, "font {path}").expect("writing to a String cannot fail");
        let bytes = std::fs::read(&path).unwrap_or_default();
        // Refusals first, as ref.cpp prints them: no names, no ppem.
        let Some((family, style)) = susanoo_font::family_style(&bytes) else {
            let line = if susanoo_font::sfnt_names(&bytes).is_none() {
                "notsfnt"
            } else {
                "openfail"
            };
            writeln!(out, "{line}").expect("writing to a String cannot fail");
            continue;
        };
        let mut names = susanoo_font::sfnt_names(&bytes).unwrap_or_default();
        names.sort_by_key(|entry| entry.key);
        for entry in &names {
            writeln!(
                out,
                "name {} {} {}",
                entry.key,
                hex(&entry.family),
                hex(&entry.subfamily)
            )
            .expect("writing to a String cannot fail");
        }
        writeln!(out, "family {} {}", hex(&family), hex(&style))
            .expect("writing to a String cannot fail");
        for height in heights() {
            let ppem = susanoo_font::windows_ppem(&bytes, height);
            writeln!(out, "ppem {height} {ppem}").expect("writing to a String cannot fail");
        }
    }
    print!("{out}");
}
