//! The WASI VM's side of the native owner's companion channels. No UI state
//! or outstanding frontend requests are stored in the guest.

use super::channel::{Action, Kind, Observation};
use super::request::Pending;

#[link(wasm_import_module = "susanoo_companion")]
unsafe extern "C" {
    fn publish_typed(
        protocol: i64,
        data: *const u8,
        len: usize,
        frame: u64,
        obs: *const u8,
        obs_len: usize,
    ) -> i32;
    fn take_typed(frame: u64, obs: *const u8, obs_len: usize, out: *mut u8) -> i32;
    fn request_take(out: *mut u8) -> i32;
    fn request_answer(id: u64, code: i32) -> i32;
    fn panel_publish(data: *const u8, len: usize);
    fn panel_take(out: *mut u8, cap: usize) -> usize;
}

pub(super) fn publish(protocol: i64, data: &[u8], frame: u64, obs: Observation) -> bool {
    let Ok(obs) = serde_json::to_vec(&obs) else {
        return false;
    };
    // SAFETY: the two buffers are readable for the synchronous call.
    unsafe {
        publish_typed(
            protocol,
            data.as_ptr(),
            data.len(),
            frame,
            obs.as_ptr(),
            obs.len(),
        ) != 0
    }
}

pub(super) fn take(frame: u64, obs: Observation) -> Option<Action> {
    let obs = serde_json::to_vec(&obs).ok()?;
    let mut out = [0; 8];
    // SAFETY: the input is readable for its length and output fits two words.
    (unsafe { take_typed(frame, obs.as_ptr(), obs.len(), out.as_mut_ptr()) } != 0).then_some(())?;
    Some(Action {
        kind: Kind::from_code(u32::from_le_bytes(out[..4].try_into().ok()?))?,
        index: i32::from_le_bytes(out[4..].try_into().ok()?),
    })
}

pub(super) fn take_request() -> Option<Pending> {
    let mut out = [0; 16];
    // SAFETY: the output is writable for 16 bytes.
    (unsafe { request_take(out.as_mut_ptr()) } != 0).then_some(())?;
    Some(Pending {
        id: u64::from_le_bytes(out[..8].try_into().ok()?),
        request: u32::from_le_bytes(out[8..12].try_into().ok()?),
        arg: i32::from_le_bytes(out[12..].try_into().ok()?),
    })
}

pub(super) fn answer_request(id: u64, code: i32) -> bool {
    // SAFETY: scalars only.
    unsafe { request_answer(id, code) != 0 }
}

pub(super) fn publish_panel(json: &str) {
    // SAFETY: the buffer is readable for the synchronous call.
    unsafe { panel_publish(json.as_ptr(), json.len()) }
}

pub(super) fn take_panel() -> Option<String> {
    let mut out = [0; 32];
    // SAFETY: the buffer is writable for the requested length.
    let len = unsafe { panel_take(out.as_mut_ptr(), out.len()) };
    if !(1..=out.len()).contains(&len) {
        return None;
    }
    String::from_utf8(out[..len].to_vec()).ok()
}
