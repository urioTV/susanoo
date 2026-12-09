//! The native channel remains the owner of the frontend mailbox. The guest
//! only sees the same game-side operations used by native Ruby.

use std::time::Instant;
use wasmtime::{Caller, Linker, Result};

use super::gpu::{bytes, write};
use crate::companion::{
    self,
    channel::{self, Kind, Observation},
};

const IMPORT: &str = "susanoo_companion";
const MAX_OBSERVATION: u32 = 4096;

fn obs<T>(c: &mut Caller<'_, T>, p: u32, n: u32) -> Result<Option<Observation>> {
    if n > MAX_OBSERVATION {
        return Ok(None);
    }
    Ok(serde_json::from_slice(bytes(c, p, n)?).ok())
}

pub(super) fn link<T: 'static>(linker: &mut Linker<T>) -> Result<()> {
    linker.func_wrap(
        IMPORT,
        "publish_typed",
        |mut c: Caller<'_, T>,
         proto: i64,
         data: u32,
         len: u32,
         frame: u64,
         observation: u32,
         observation_len: u32|
         -> Result<i32> {
            if len as usize > channel::MAX_SNAPSHOT_BYTES {
                return Ok(0);
            }
            let Some(observation) = obs(&mut c, observation, observation_len)? else {
                return Ok(0);
            };
            let json = bytes(&mut c, data, len)?;
            Ok(i32::from(
                channel::shared()
                    .publish(proto, json, frame, observation, Instant::now())
                    .is_ok(),
            ))
        },
    )?;
    linker.func_wrap(
        IMPORT,
        "take_typed",
        |mut c: Caller<'_, T>, frame: u64, p: u32, n: u32, out: u32| -> Result<i32> {
            let Some(observation) = obs(&mut c, p, n)? else {
                return Ok(0);
            };
            let Some(action) = channel::shared().take(frame, observation) else {
                return Ok(0);
            };
            let kind: u32 = match action.kind {
                Kind::Action => 0,
                Kind::Fight => 1,
                Kind::Switch => 2,
                Kind::Back => 3,
            };
            let mut reply = [0; 8];
            reply[..4].copy_from_slice(&kind.to_le_bytes());
            reply[4..].copy_from_slice(&action.index.to_le_bytes());
            write(&mut c, out, &reply)?;
            Ok(1)
        },
    )?;
    linker.func_wrap(
        IMPORT,
        "request_take",
        |mut c: Caller<'_, T>, out: u32| -> Result<i32> {
            let Some(req) = channel::shared().take_request(Instant::now()) else {
                return Ok(0);
            };
            let mut reply = [0; 16];
            reply[..8].copy_from_slice(&req.id.to_le_bytes());
            reply[8..12].copy_from_slice(&req.request.to_le_bytes());
            reply[12..].copy_from_slice(&req.arg.to_le_bytes());
            write(&mut c, out, &reply)?;
            Ok(1)
        },
    )?;
    linker.func_wrap(IMPORT, "request_answer", |id: u64, code: i32| {
        i32::from(channel::shared().answer_request(id, code, Instant::now()))
    })?;
    linker.func_wrap(
        IMPORT,
        "panel_publish",
        |mut c: Caller<'_, T>, p: u32, n: u32| -> Result<()> {
            if n as usize <= channel::MAX_SNAPSHOT_BYTES
                && let Ok(json) = std::str::from_utf8(bytes(&mut c, p, n)?)
            {
                companion::publish_panel_json(json.to_owned());
            }
            Ok(())
        },
    )?;
    linker.func_wrap(
        IMPORT,
        "panel_take",
        |mut c: Caller<'_, T>, out: u32, cap: u32| -> Result<u32> {
            let Some(action) =
                companion::take_panel_action().filter(|action| action.len() <= cap as usize)
            else {
                return Ok(0);
            };
            write(&mut c, out, action.as_bytes())?;
            Ok(action.len() as u32)
        },
    )?;
    Ok(())
}
