//! The native build prints the checked-in oracle, bit for bit.
#[test]
fn oracle_matches_expected() {
    let expected = include_str!("../oracle/expected.txt");
    assert_eq!(susanoo_wasm_scene_probe::oracle(), expected);
}
