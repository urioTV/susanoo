//! The companion: what an Essentials-based game already knows, for the second
//! screen.
//!
//! The game is Ruby; its party, bag, dex, money, badges and map are ordinary
//! objects. A small script (`companion.rb`) is evaluated after the game's own
//! scripts and before `rgss_main`, hooks `Graphics.update` and, a few times a
//! second, hands a plain Hash to [`publish`] — a Rust module function. Here the
//! Hash becomes JSON, cached by a version counter the host polls.
//!
//! The channel is read-only and one way. Nothing here calls back into the game
//! outside a magnus call, nothing raises into it (the script rescues its own
//! errors), and a game without `$Trainer` simply publishes nothing.
//!
//! A game is never written to: the script is the app's, evaluated from memory.
//! An app may opt into a different preload (PokeDaisy's extractor) and the typed
//! channel it uses instead of this module's Hash: `channel.rs` and
//! `docs/companion-channel.md`. Without the opt-in, nothing here changes.

use std::sync::Mutex;
#[cfg(not(target_os = "wasi"))]
use std::sync::OnceLock;

use magnus::TryConvert;
use magnus::rb_sys::AsRawValue;
use magnus::value::ReprValue;
use magnus::{RArray, RHash, RString, Ruby, Value};

pub mod abi;
pub mod channel;
mod channel_ruby;
#[cfg(target_os = "wasi")]
mod guest;
pub mod request;

/// The script the VM evaluates once, before the game's `rgss_main` block.
const SCRIPT: &str = include_str!("companion.rb");

/// The app's PokeDaisy preload, if the app opted in: evaluated in place of the
/// launcher's script, after the channel module is defined (`channel_ruby.rs`).
static POKEDAISY_PRELOAD: Mutex<Option<String>> = Mutex::new(None);

/// Opts the next VM into the PokeDaisy channel: `source` is the app-owned,
/// trusted preload (PokeDaisy's extractor) and replaces the launcher's companion
/// for that VM. Without it nothing changes: the launcher's companion runs as it
/// always did. Called by the host before the game starts.
pub fn enable_pokedaisy_preload(source: String) {
    *POKEDAISY_PRELOAD
        .lock()
        .unwrap_or_else(|poison| poison.into_inner()) = Some(source);
}

/// The preload the app opted into, if any.
fn pokedaisy_preload() -> Option<String> {
    POKEDAISY_PRELOAD
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
}

/// The panel's answer to the battle question the game is waiting on, as
/// `"command:2"` or `"move:1"`. Read once by the game's own wait loop.
static ACTION: Mutex<Option<String>> = Mutex::new(None);

/// The newest snapshot, `None` until the game published one.
static SNAPSHOT: Mutex<Option<String>> = Mutex::new(None);
/// Bumped with every stored snapshot, so the host can skip unchanged polls.
static VERSION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// The one thing logged once when the script first publishes.
#[cfg(not(target_os = "wasi"))]
static ANNOUNCED: OnceLock<()> = OnceLock::new();

/// Evaluates the companion script in a running VM. Called once per Reset, before
/// the game's main block; the script itself refuses to hook `Graphics.update`
/// twice, so a reload installs nothing new.
pub fn install(ruby: &Ruby) -> Result<(), String> {
    if let Some(source) = pokedaisy_preload() {
        return install_pokedaisy(ruby, &source);
    }
    define_host(ruby).map_err(|error| format!("the companion module: {error}"))?;
    ruby.eval::<Value>(SCRIPT)
        .map(|_| {
            crate::host::log("companion: installed");
        })
        .map_err(|error| format!("the companion script: {error}"))
}

/// The opted-in path: `SusanooCompanionChannel` first, then the app's preload
/// that uses it. The launcher's `SusanooHost` and its script stay out of this VM.
fn install_pokedaisy(ruby: &Ruby, source: &str) -> Result<(), String> {
    channel_ruby::define(ruby).map_err(|error| format!("the channel module: {error}"))?;
    ruby.eval::<Value>(source)
        .map(|_| {
            crate::host::log("companion: the PokeDaisy preload installed");
        })
        .map_err(|error| format!("the PokeDaisy preload: {error}"))
}

/// `SusanooHost.publish(hash)`: the game's snapshot, as JSON and a new version.
/// A malformed Hash is dropped rather than raised: the game must never see it.
fn define_host(ruby: &Ruby) -> Result<(), magnus::Error> {
    let host = ruby.define_module("SusanooHost")?;
    host.define_module_function("publish", magnus::function!(publish, 1))?;
    host.define_module_function("take_action", magnus::function!(take_action, 0))?;
    Ok(())
}

/// The panel's battle answer, consumed by the call: `nil` when there is none.
fn take_action(ruby: &Ruby) -> Result<Value, magnus::Error> {
    #[cfg(target_os = "wasi")]
    let taken = guest::take_panel();
    #[cfg(not(target_os = "wasi"))]
    let taken = take_panel_action();
    match taken {
        Some(action) => Ok(ruby.str_new(&action).as_value()),
        None => Ok(ruby.qnil().as_value()),
    }
}

#[cfg(not(target_os = "wasi"))]
pub(crate) fn take_panel_action() -> Option<String> {
    ACTION
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .take()
}

/// The panel chose a battle command: `command` or `move`, with its index.
/// Answered `false` when no game is waiting for one.
pub fn set_action(kind: &str, index: i32) -> bool {
    let waiting = SNAPSHOT
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .as_ref()
        .is_some_and(|json| json.contains("\"battle\":{"));
    if !waiting {
        return false;
    }
    *ACTION.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(format!("{kind}:{index}"));
    true
}

/// The one entry the game calls. Never raises into the game: a snapshot too
/// broken to serialise leaves the previous one in place.
fn publish(ruby: &Ruby, hash: Value) -> Result<Value, magnus::Error> {
    let Some(hash) = RHash::from_value(hash) else {
        return Ok(ruby.qnil().as_value());
    };
    let Some(json) =
        to_json(ruby, hash.as_value()).and_then(|value| serde_json::to_string(&value).ok())
    else {
        return Ok(ruby.qnil().as_value());
    };
    #[cfg(target_os = "wasi")]
    guest::publish_panel(&json);
    #[cfg(not(target_os = "wasi"))]
    publish_panel_json(json);
    Ok(ruby.qnil().as_value())
}

#[cfg(not(target_os = "wasi"))]
pub(crate) fn publish_panel_json(json: String) {
    let mut slot = SNAPSHOT.lock().unwrap_or_else(|poison| poison.into_inner());
    *slot = Some(json.clone());
    VERSION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if ANNOUNCED.set(()).is_ok() {
        let summary = serde_json::from_str::<serde_json::Value>(&json)
            .ok()
            .map(|value| {
                let count = |key: &str| {
                    value
                        .get(key)
                        .and_then(serde_json::Value::as_array)
                        .map_or(0, Vec::len)
                };
                format!("party {}, bag {}", count("party"), count("bag"))
            })
            .unwrap_or_else(|| "unparsed".to_string());
        crate::host::log(&format!("companion: first snapshot ({summary}): {json}"));
    }
}

/// The snapshot with its version, or `None` before the game published one.
pub fn latest() -> Option<(u64, String)> {
    let version = VERSION.load(std::sync::atomic::Ordering::Relaxed);
    if version == 0 {
        return None;
    }
    let slot = SNAPSHOT.lock().unwrap_or_else(|poison| poison.into_inner());
    slot.clone().map(|json| (version, json))
}

/// Forgets the snapshot: a new run must not inherit the last one's data.
/// Forgets a pending answer too: it belongs to the run that asked.
pub fn clear() {
    *ACTION.lock().unwrap_or_else(|poison| poison.into_inner()) = None;
    *SNAPSHOT.lock().unwrap_or_else(|poison| poison.into_inner()) = None;
    VERSION.store(0, std::sync::atomic::Ordering::Relaxed);
    channel::shared().clear();
}

/// A Ruby value as JSON: strings, numbers, booleans, arrays and hashes of them.
/// Anything else (an object, a symbol) becomes its `to_s`, so the snapshot is
/// never a reason for the game to work harder than it already does.
fn to_json(ruby: &Ruby, value: Value) -> Option<serde_json::Value> {
    use serde_json::Value as Json;

    if value.is_nil() {
        return Some(Json::Null);
    }
    // `bool::try_convert` follows Ruby truthiness (every non-nil value is true),
    // so the two objects are compared instead.
    let raw = value.as_raw();
    if raw == ruby.qtrue().as_raw() {
        return Some(Json::Bool(true));
    }
    if raw == ruby.qfalse().as_raw() {
        return Some(Json::Bool(false));
    }
    if let Ok(number) = i64::try_convert(value) {
        return Some(Json::from(number));
    }
    if let Ok(number) = f64::try_convert(value) {
        return Some(Json::from(number));
    }
    if let Some(text) = RString::from_value(value) {
        return Some(Json::String(text.to_string().unwrap_or_default()));
    }
    if let Some(array) = RArray::from_value(value) {
        let items: Vec<Json> = (0..array.len())
            .filter_map(|index| array.entry(index as isize).ok())
            .map(|item| to_json(ruby, item).unwrap_or(Json::Null))
            .collect();
        return Some(Json::Array(items));
    }
    if let Some(hash) = RHash::from_value(value) {
        let mut object = serde_json::Map::new();
        let mut failure = None;
        let _ = hash.foreach(|key, item| {
            let name = RString::from_value(key)
                .and_then(|text| text.to_string().ok())
                .unwrap_or_else(|| format!("{key:?}"));
            match to_json(ruby, item) {
                Some(json) => {
                    object.insert(name, json);
                }
                None => failure = Some(()),
            }
            Ok(magnus::r_hash::ForEach::Continue)
        });
        return failure.is_none().then_some(Json::Object(object));
    }
    // A symbol, a time, a game object: its own text is the honest answer.
    value
        .funcall::<_, _, RString>("to_s", ())
        .ok()
        .and_then(|text| text.to_string().ok())
        .map(Json::String)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests below use the launcher's statics and the process-wide channel,
    /// which are shared: the test harness runs them in parallel unless they take
    /// turns.
    static TURNS: Mutex<()> = Mutex::new(());

    #[test]
    fn an_action_is_only_taken_while_a_battle_waits_for_one() {
        let _turn = TURNS.lock().unwrap_or_else(|poison| poison.into_inner());
        clear();
        assert!(!set_action("command", 0), "no game is waiting");
        // A published snapshot without a battle question refuses it too: the tap
        // must not queue a command for the next turn.
        *SNAPSHOT.lock().unwrap() = Some("{\"party\":[]}".to_string());
        VERSION.store(1, std::sync::atomic::Ordering::Relaxed);
        assert!(!set_action("move", 1));
        *SNAPSHOT.lock().unwrap() = Some("{\"battle\":{\"kind\":\"move\"}}".to_string());
        assert!(set_action("move", 1));
        clear();
        assert!(!set_action("move", 1), "a cleared run takes nothing");
    }

    #[test]
    fn a_missing_snapshot_is_none_and_a_new_run_clears_the_old_one() {
        let _turn = TURNS.lock().unwrap_or_else(|poison| poison.into_inner());
        clear();
        assert!(latest().is_none());
        *SNAPSHOT.lock().unwrap() = Some("{}".to_string());
        VERSION.store(1, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(latest().map(|(_, json)| json), Some("{}".to_string()));
        clear();
        assert!(latest().is_none());
    }

    #[test]
    fn a_new_run_drops_a_pending_request_and_its_taker() {
        let _turn = TURNS.lock().unwrap_or_else(|poison| poison.into_inner());
        let now = std::time::Instant::now();
        clear();
        assert_eq!(channel::shared().take_request(now), None, "nothing queued");
        let id = channel::shared()
            .request(request::SAVE, 0, now)
            .expect("queued");
        assert_eq!(
            channel::shared().request_result(id, now),
            request::Status::Pending
        );
        clear();
        assert_eq!(
            channel::shared().request_result(id, now),
            request::Status::Unknown,
            "the last run's request is not this run's"
        );
        assert_eq!(
            channel::shared().request(request::SAVE, 0, now),
            Err(request::Refusal::NoGame),
            "the next run's preload has to take one first"
        );
    }
}
