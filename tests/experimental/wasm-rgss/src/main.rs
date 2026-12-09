//! Native side of the probe: prints the item text for every description file
//! given on the command line, in the order given, on one retained scene.
//!
//! The host writes each frame's description to disk, so running this binary
//! over the control process's files is the native/wasm parity check: the same
//! guest-produced descriptions must describe the same quads natively and in
//! the wasm32 module. A refused description makes the run fail, so a buffer the
//! host encoder got wrong cannot pass as an empty frame.
fn main() {
    let mut failed = false;
    for path in std::env::args().skip(1) {
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!("native: {path}: {error}");
                failed = true;
                continue;
            }
        };
        match susanoo_wasm_rgss_probe::run_bytes(&bytes) {
            Ok(text) => print!("{text}"),
            Err(error) => {
                eprintln!("native: {path}: refused ({error})");
                failed = true;
            }
        }
    }
    if failed {
        std::process::exit(1);
    }
}
