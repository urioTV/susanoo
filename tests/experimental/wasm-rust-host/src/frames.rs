//! The frame schedule and the per-boundary checks.
//!
//! Both are ported verbatim from `../wasm-state/frame_yield.mjs`, so the native
//! host and the JavaScript host drive the same fixture with the same input and
//! assert the same state at every boundary.

use serde_json::Value;

/// One host step per frame. `keys` is what the frontend sends into the fiber.
pub const SCHEDULE: &[(u32, &[&str])] = &[
    (1, &[]),
    (2, &["none"]),
    (3, &["C"]),
    (4, &["C"]),
    (5, &["C"]),     // dialog open, one line left -> snapshot A
    (6, &["C"]),     // dialog closes
    (7, &["B"]),     // battle round 1
    (8, &["none"]),  // battle round 2 -> snapshot B
    (9, &["ABORT"]), // rescue + ensure of a pre-snapshot region
    (10, &["none"]),
    (11, &["C"]), // dialog again
    (12, &["C"]),
];

/// The one-line guest program a host step is: `Susanoo.step([:C])`.
pub fn step_source(keys: &[&str]) -> String {
    let list = keys
        .iter()
        .map(|k| format!(":{k}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("Susanoo.step([{list}])")
}

/// The guest's per-frame lines (`FRAME {...}`), parsed.
pub fn frames_of(text: &str) -> Vec<Value> {
    text.lines()
        .filter_map(|line| line.strip_prefix("FRAME "))
        .filter_map(|json| serde_json::from_str::<Value>(json).ok())
        .collect()
}

fn field(record: &Value, name: &str) -> Value {
    record.get(name).cloned().unwrap_or(Value::Null)
}

/// The expected state at a boundary, as (field, value) pairs.
fn expected(step: u32) -> Vec<(&'static str, Value)> {
    use serde_json::json;
    match step {
        1 => vec![
            ("hp", json!(60)),
            ("dialog", json!(false)),
            ("dialog_index", json!(0)),
            ("battle_round", json!(0)),
            ("shown", json!([])),
        ],
        3 => vec![("dialog", json!(true)), ("dialog_index", json!(0))],
        4 => vec![("dialog", json!(true)), ("dialog_index", json!(1))],
        5 => vec![("dialog", json!(true)), ("dialog_index", json!(2))],
        6 => vec![
            ("dialog", json!(false)),
            ("dialog_index", json!(3)),
            ("shown", json!(["dialog_closed"])),
        ],
        7 => vec![
            ("hp", json!(45)),
            ("battle_round", json!(1)),
            ("battle_log", json!(["round1"])),
        ],
        8 => vec![
            ("hp", json!(25)),
            ("battle_round", json!(2)),
            ("battle_log", json!(["round1", "round2"])),
        ],
        9 => vec![
            ("hp", json!(25)),
            ("battle_round", json!(2)),
            (
                "shown",
                json!([
                    "dialog_closed",
                    "rescue:aborted in round 2",
                    "ensure:battle(round1,round2)hp=25",
                    "battle_returned",
                ]),
            ),
        ],
        11 => vec![("dialog", json!(true)), ("dialog_index", json!(0))],
        12 => vec![("dialog", json!(true)), ("dialog_index", json!(1))],
        _ => Vec::new(),
    }
}

/// The resource ids the guest still holds, from the frame records.
pub fn resource_ids(records: &[Value]) -> Vec<u32> {
    let mut ids: Vec<u32> = records
        .iter()
        .flat_map(|rec| {
            field(rec, "resources")
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter_map(|id| id.as_u64().map(|id| id as u32))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Every boundary in `records` must be the next frame after `start_step`, carry
/// the scheduled input, and show the state the fixture promises.
pub fn check_frames(records: &[Value], start_step: u32, label: &str) -> Result<(), String> {
    for (i, record) in records.iter().enumerate() {
        let step = start_step + i as u32;
        let frame = field(record, "frame").as_u64().unwrap_or_default();
        if frame != step as u64 {
            return Err(format!("{label}: boundary {} is frame {frame}", i + 1));
        }
        let got_keys = field(record, "keys");
        let want_keys: Vec<&str> = SCHEDULE
            .get((step - 1) as usize)
            .map(|(_, keys)| keys.to_vec())
            .unwrap_or_default();
        if got_keys != serde_json::json!(want_keys) {
            return Err(format!(
                "{label}: keys delivered to frame {step}: got {got_keys}, want {want_keys:?}"
            ));
        }
        let stack = field(record, "stack");
        if stack.as_array().map(Vec::is_empty).unwrap_or(true) {
            return Err(format!("{label}: frame {step} has no stack"));
        }
        for (name, want) in expected(step) {
            let got = field(record, name);
            if got != want {
                return Err(format!(
                    "{label}: frame {step} {name}: got {got}, want {want}"
                ));
            }
        }
    }
    Ok(())
}
