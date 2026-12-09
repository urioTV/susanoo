//! Native side of the probe: prints the oracle the wasm build must match.
fn main() {
    print!("{}", susanoo_wasm_scene_probe::oracle());
}
