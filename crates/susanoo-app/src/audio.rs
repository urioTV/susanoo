//! Game audio, played by Susanoo instead of the engine's OpenAL stack.
//!
//! The engine keeps what is RGSS-specific about files (names without
//! extensions, archives, errors for missing files) and calls the host ABI's
//! `MkxpzHostAudio` table with a file's bytes. Here they are decoded by
//! `susanoo_audio::decode` and mixed by `susanoo_audio::mixer::Mixer`, which
//! runs inside cpal's output callback.
//!
//! Decoding happens on the game thread, outside the mixer lock, so the audio
//! callback never waits for a file to be parsed.
//!
//! MIDI needs a General MIDI bank. Susanoo ships one, so MIDI plays without
//! setup; Settings → Audio names another file and wins over it.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use susanoo_audio::decode::{self, MidiSettings, PcmCache};
use susanoo_audio::mixer::{Group, Mixer, MixerConfig, PlayPlan, Stream};
use susanoo_audio::source::{CHANNELS, Feed};
use susanoo_core::engine::LaunchSettings;
use susanoo_core::soundfont;

use crate::host::log;
use crate::{files, vfs_host};

/// Requested output rate when the device cannot be queried; a device that
/// answers chooses its own rate, and the mixer resamples to it.
const OUTPUT_RATE: u32 = 48_000;
/// Frames per callback, when the device accepts that size: about 21 ms at
/// 48 kHz, short enough for sound effects to feel immediate.
const CALLBACK_FRAMES: u32 = 1024;
/// Decoded sound effects kept in memory (mkxp-z keeps 10 MB too).
const SE_CACHE_BYTES: usize = 10 * 1024 * 1024;

/// RGSS3's track argument that means "every BGM track"
/// (`Audio::bgmPlay` and the rest: -127).
const ALL_TRACKS: c_int = -127;

/// What `call` answers (`MKXPZ_AUDIO_*` in the old host ABI).
const OK: c_int = 0;
const NO_TRACK: c_int = -1;
const NO_FILE: c_int = -2;
const NEEDS_FILE: c_int = 1;

/// The `MkxpzAudioOp` values `call` answers, in header order.
const BGM_PLAY: c_int = 0;
const BGM_STOP: c_int = 1;
const BGM_FADE: c_int = 2;
const BGM_VOLUME: c_int = 3;
const BGM_SET_VOLUME: c_int = 4;
const BGM_POSITION: c_int = 5;
const BGS_PLAY: c_int = 6;
const BGS_STOP: c_int = 7;
const BGS_FADE: c_int = 8;
const BGS_POSITION: c_int = 9;
const ME_PLAY: c_int = 10;
const ME_STOP: c_int = 11;
const ME_FADE: c_int = 12;
const SE_PLAY: c_int = 13;
const SE_STOP: c_int = 14;
const RESET: c_int = 15;

/// `MkxpzAudioCall` from the old host ABI.
#[repr(C)]
pub struct AudioCall {
    op: c_int,
    track: c_int,
    volume: c_int,
    pitch: c_int,
    ms: c_int,
    pos: f64,
    key: *const c_char,
}

/// `MkxpzAudioResult` from the old host ABI.
#[repr(C)]
#[derive(Default)]
pub struct AudioResult {
    value: f64,
    number: c_int,
    max_track: c_int,
}

/// `MkxpzHostAudio` from the old host ABI.
#[repr(C)]
pub struct HostAudio {
    configure: unsafe extern "C" fn(*mut c_void, c_int, c_int),
    prepare: unsafe extern "C" fn(*mut c_void, c_int, c_int, *const c_char, c_int, c_int) -> c_int,
    start: unsafe extern "C" fn(
        *mut c_void,
        c_int,
        c_int,
        *const c_char,
        *const u8,
        usize,
        *const c_char,
        c_int,
        c_int,
        f64,
    ),
    stop: unsafe extern "C" fn(*mut c_void, c_int, c_int),
    fade: unsafe extern "C" fn(*mut c_void, c_int, c_int, c_int),
    position: unsafe extern "C" fn(*mut c_void, c_int, c_int) -> f64,
    get_volume: unsafe extern "C" fn(*mut c_void, c_int, c_int) -> c_int,
    set_volume: unsafe extern "C" fn(*mut c_void, c_int, c_int, c_int),
    se_cached: unsafe extern "C" fn(*mut c_void, *const c_char, c_int, c_int) -> c_int,
    se_play: unsafe extern "C" fn(
        *mut c_void,
        *const c_char,
        *const u8,
        usize,
        *const c_char,
        c_int,
        c_int,
    ),
    se_stop: unsafe extern "C" fn(*mut c_void),
    reset: unsafe extern "C" fn(*mut c_void),
    movie_start: unsafe extern "C" fn(*mut c_void, c_int, c_int, c_int),
    movie_queue: unsafe extern "C" fn(*mut c_void, *const f32, c_int),
    movie_queued: unsafe extern "C" fn(*mut c_void) -> c_int,
    movie_stop: unsafe extern "C" fn(*mut c_void),
    call: unsafe extern "C" fn(*mut c_void, *const AudioCall, *mut AudioResult) -> c_int,
    user: *mut c_void,
}

/// The table handed to the engine.
pub const HOST_AUDIO: HostAudio = HostAudio {
    configure,
    prepare,
    start,
    stop,
    fade,
    position,
    get_volume,
    set_volume,
    se_cached,
    se_play,
    se_stop,
    reset,
    movie_start: movie_start_entry,
    movie_queue: movie_queue_entry,
    movie_queued: movie_queued_entry,
    movie_stop: movie_stop_entry,
    call,
    user: std::ptr::null_mut(),
};

/// What the player chose in settings, fixed before the engine starts.
struct Preferences {
    midi: MidiSettings,
    music: f32,
    effects: f32,
}

static PREFERENCES: OnceLock<Preferences> = OnceLock::new();

/// The mixer, shared by the game thread and the output callback.
static MIXER: Mutex<Option<Mixer>> = Mutex::new(None);

/// The playing movie's soundtrack and its channel count.
static MOVIE: Mutex<Option<(Feed, usize)>> = Mutex::new(None);

/// The output stream. Kept alive for the whole process.
static OUTPUT: Mutex<Option<cpal::Stream>> = Mutex::new(None);

/// Set once the mix first carries sound (logged once, as a health check).
static AUDIBLE: AtomicBool = AtomicBool::new(false);

/// BGM tracks the mixer was configured with; at least one. The track rules
/// need it before a mixer exists.
static BGM_TRACKS: AtomicUsize = AtomicUsize::new(1);

/// Decoded sound effects; only the game thread uses it.
static SE_CACHE: Mutex<Option<PcmCache>> = Mutex::new(None);

fn mixer<R>(action: impl FnOnce(&mut Mixer) -> R) -> Option<R> {
    let mut guard = MIXER.lock().unwrap_or_else(|poison| poison.into_inner());
    guard.as_mut().map(action)
}

/// Reads the player's audio settings (SoundFont, volumes) before the engine
/// starts. A SoundFont that cannot be read only disables MIDI.
pub fn install(settings: &LaunchSettings) {
    let source = soundfont::resolve(settings.soundfont.as_deref());
    if let Some(path) = settings.soundfont.as_deref()
        && !matches!(source.as_ref(), Some(soundfont::Source::Custom(_)))
    {
        // A typo costs the player their own bank, not MIDI playback.
        log(&format!(
            "audio: cannot read SoundFont {}: not a file, using the bundled one",
            path.display()
        ));
    }
    let soundfont = match source {
        Some(source) => load(&source),
        None => {
            log("audio: no SoundFont: MIDI stays silent");
            None
        }
    };
    let _ = PREFERENCES.set(Preferences {
        midi: MidiSettings { soundfont },
        music: f32::from(settings.music_volume.min(100)) / 100.0,
        effects: f32::from(settings.effects_volume.min(100)) / 100.0,
    });
}

/// Reads and parses one bank; a failure is logged and only costs MIDI.
fn load(source: &soundfont::Source) -> Option<Arc<decode::SoundFont>> {
    let bytes = match read(source) {
        Ok(bytes) => bytes,
        Err(err) => {
            log(&format!("audio: cannot read SoundFont: {err}"));
            return None;
        }
    };
    match decode::load_soundfont(&bytes) {
        Ok(font) => {
            log(&format!(
                "audio: soundfont {} ({}), {} presets",
                source.name(),
                source.kind(),
                font.get_presets().len()
            ));
            Some(font)
        }
        Err(err) => {
            log(&format!(
                "audio: bad SoundFont {}: {err}",
                source.path().display()
            ));
            None
        }
    }
}

/// The bank's bytes: a file, or the APK asset on Android.
fn read(source: &soundfont::Source) -> Result<Vec<u8>, String> {
    #[cfg(target_os = "android")]
    if let soundfont::Source::Bundled(asset) = source {
        return read_asset(asset);
    }
    let path = source.path();
    std::fs::read(path).map_err(|err| format!("{}: {err}", path.display()))
}

/// Reads an APK asset through the NDK's `AAssetManager`, which is the only
/// way to reach one. The whole file is wanted: rustysynth takes a byte stream,
/// not a path.
///
/// The Java context comes from `ndk_context`, which the android-activity entry
/// initialises. Until that entry is in place `ndk_context` panics; that is
/// caught here and reported as an error, so MIDI stays silent instead of the
/// process aborting.
#[cfg(target_os = "android")]
fn read_asset(asset: &std::path::Path) -> Result<Vec<u8>, String> {
    use std::ffi::CString;

    use jni::objects::JObject;
    use jni::strings::JNIString;

    /// Big enough to keep the call count low without a large stack frame.
    const CHUNK: usize = 128 * 1024;
    /// `AASSET_MODE_STREAMING`: sequential reads.
    const AASSET_MODE_STREAMING: c_int = 2;

    #[link(name = "android")]
    unsafe extern "C" {
        fn AAssetManager_fromJava(env: *mut c_void, asset_manager: *mut c_void) -> *mut c_void;
        fn AAssetManager_open(
            manager: *mut c_void,
            filename: *const c_char,
            mode: c_int,
        ) -> *mut c_void;
        fn AAsset_getLength64(asset: *mut c_void) -> i64;
        fn AAsset_read(asset: *mut c_void, buffer: *mut c_void, count: usize) -> c_int;
        fn AAsset_close(asset: *mut c_void);
    }

    let name = CString::new(asset.to_string_lossy().as_bytes())
        .map_err(|_| format!("bad asset name: {}", asset.display()))?;
    let context = std::panic::catch_unwind(ndk_context::android_context).map_err(|_| {
        log("audio: reading the APK asset needs the android-activity entry");
        format!("asset {}: no Android context", asset.display())
    })?;
    // SAFETY: the context is the process's JavaVM and activity, as
    // ndk_context documents; they stay valid for the process lifetime.
    let vm = unsafe { jni::JavaVM::from_raw(context.vm().cast()) };
    let activity = context.context();
    let found = vm
        .attach_current_thread(|env| -> jni::errors::Result<Option<Vec<u8>>> {
            // SAFETY: the activity is a live local reference for this scope.
            let activity = unsafe { JObject::from_raw(env, activity.cast()) };
            let manager = env
                .call_method(
                    &activity,
                    JNIString::new("getAssets"),
                    jni::jni_sig!("()Landroid/content/res/AssetManager;"),
                    &[],
                )?
                .l()?;
            // SAFETY: `env` and the manager are valid for the call; the
            // manager reference lives until the end of this closure, which
            // is as long as the returned AAssetManager is used.
            let manager =
                unsafe { AAssetManager_fromJava(env.get_raw().cast(), manager.into_raw().cast()) };
            if manager.is_null() {
                return Ok(None);
            }
            // SAFETY: `manager` and `name` are valid; a null result is handled.
            let handle =
                unsafe { AAssetManager_open(manager, name.as_ptr(), AASSET_MODE_STREAMING) };
            if handle.is_null() {
                return Ok(None);
            }
            // SAFETY: `handle` is open until the AAsset_close below.
            let length = unsafe { AAsset_getLength64(handle) };
            let mut bytes = Vec::with_capacity(usize::try_from(length).unwrap_or(0));
            let mut chunk = vec![0u8; CHUNK];
            loop {
                // SAFETY: `chunk` has CHUNK writable bytes; `handle` is open.
                let read = unsafe { AAsset_read(handle, chunk.as_mut_ptr().cast(), chunk.len()) };
                let Ok(read) = usize::try_from(read) else {
                    break; // negative: a read error
                };
                if read == 0 {
                    break;
                }
                bytes.extend_from_slice(&chunk[..read]);
            }
            // SAFETY: closing the handle opened above.
            unsafe { AAsset_close(handle) };
            Ok(Some(bytes))
        })
        .map_err(|err| format!("asset {}: JNI: {err}", asset.display()))?;
    let Some(bytes) = found else {
        return Err(format!("asset {}: not found", asset.display()));
    };
    if bytes.is_empty() {
        return Err(format!("asset {} is empty", asset.display()));
    }
    Ok(bytes)
}

fn midi() -> MidiSettings {
    PREFERENCES
        .get()
        .map(|preferences| preferences.midi.clone())
        .unwrap_or_default()
}

/// Renders one callback's worth of stereo frames into `out`: the mix, or
/// silence before the mixer exists or when rendering panics. Shared by every
/// sample format; the device conversion happens after it.
///
/// A paused game gets silence *and* a mixer that does not advance: the callback
/// keeps the device fed, but `Mixer::render` is not called, so the play position
/// of every stream (what `Audio.bgm_pos` reports) stays where the listener was
/// instead of running on muted. Continuing picks the mix up at that sample.
fn fill(slot: &Mutex<Option<Mixer>>, out: &mut [f32]) {
    if crate::pause::paused() {
        out.fill(0.0);
        return;
    }
    let rendered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut guard = slot.lock().unwrap_or_else(|poison| poison.into_inner());
        guard.as_mut().map(|mixer| mixer.render(out)).is_some()
    }));
    if !matches!(rendered, Ok(true)) {
        out.fill(0.0);
    } else if !AUDIBLE.load(Ordering::Relaxed) && out.iter().any(|sample| sample.abs() > 1e-4) {
        AUDIBLE.store(true, Ordering::Relaxed);
        log("audio: the mix is audible");
    }
}

/// Writes the stereo mix `stereo` (interleaved L/R) into the device buffer
/// `out`, `channels` per frame. Mono gets the average of the pair; more than
/// two channels get the front pair and silence elsewhere.
fn map_frames<T: Copy>(
    stereo: &[f32],
    out: &mut [T],
    channels: usize,
    silence: T,
    convert: impl Fn(f32) -> T,
) {
    let (frames, _) = stereo.as_chunks::<CHANNELS>();
    for (frame, device) in frames.iter().zip(out.chunks_exact_mut(channels)) {
        let (left, right) = (frame[0], frame[1]);
        if channels == 1 {
            device[0] = convert((left + right) * 0.5);
        } else {
            device[0] = convert(left);
            device[1] = convert(right);
            device[2..].fill(silence);
        }
    }
}

/// Builds the output stream for device samples of type `T`.
fn build_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample + cpal::FromSample<f32> + Send + 'static,
{
    let channels = usize::from(config.channels).max(1);
    let mut stereo = Vec::new();
    device
        .build_output_stream::<T, _, _>(
            config,
            move |data: &mut [T], _info: &cpal::OutputCallbackInfo| {
                // Silence first: a partial frame at the end stays silent.
                data.fill(T::EQUILIBRIUM);
                stereo.resize(data.len() / channels * CHANNELS, 0.0);
                fill(&MIXER, &mut stereo);
                map_frames(&stereo, data, channels, T::EQUILIBRIUM, T::from_sample);
            },
            |err| log(&format!("audio: output stream: {err}")),
            None,
        )
        .map_err(|err| err.to_string())
}

/// Opens the default output device and starts it; returns its rate, which
/// the mixer resamples to.
fn open_device() -> Result<u32, String> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("no audio output device")?;
    let (config, format) = match device.default_output_config() {
        Ok(supported) => {
            let buffer_size = match supported.buffer_size() {
                cpal::SupportedBufferSize::Range { min, max }
                    if (*min..=*max).contains(&CALLBACK_FRAMES) =>
                {
                    cpal::BufferSize::Fixed(CALLBACK_FRAMES)
                }
                _ => cpal::BufferSize::Default,
            };
            let config = cpal::StreamConfig {
                buffer_size,
                ..supported.config()
            };
            (config, supported.sample_format())
        }
        Err(err) => {
            // The device answers nothing: try the defaults the mixer started with.
            log(&format!(
                "audio: no default output config ({err}): using {OUTPUT_RATE} Hz stereo"
            ));
            let config = cpal::StreamConfig {
                channels: CHANNELS as u16,
                sample_rate: OUTPUT_RATE,
                buffer_size: cpal::BufferSize::Default,
            };
            (config, cpal::SampleFormat::F32)
        }
    };
    let rate = config.sample_rate;
    let stream = match format {
        cpal::SampleFormat::F32 => build_stream::<f32>(&device, config),
        cpal::SampleFormat::I16 => build_stream::<i16>(&device, config),
        cpal::SampleFormat::U16 => build_stream::<u16>(&device, config),
        cpal::SampleFormat::I32 => build_stream::<i32>(&device, config),
        other => Err(format!("unsupported sample format {other:?}")),
    }?;
    stream
        .play()
        .map_err(|err| format!("cannot start output: {err}"))?;
    *OUTPUT.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(stream);
    Ok(rate)
}

/// Runs `action`, logging instead of unwinding into C++.
fn guarded<R>(name: &str, fallback: R, action: impl FnOnce() -> R) -> R {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(action)).unwrap_or_else(|_| {
        log(&format!("audio: {name} panicked"));
        fallback
    })
}

fn stream(stream: c_int, track: c_int) -> Option<Stream> {
    match stream {
        0 => Some(Stream::Bgm(usize::try_from(track).unwrap_or(0))),
        1 => Some(Stream::Bgs),
        2 => Some(Stream::Me),
        _ => None,
    }
}

/// # Safety
/// `text` must be null or a valid C string for the call.
unsafe fn text(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: forwarded precondition.
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

/// # Safety
/// `data` must be null or point to `size` readable bytes for the call.
unsafe fn bytes(data: *const u8, size: usize) -> Vec<u8> {
    if data.is_null() || size == 0 {
        return Vec::new();
    }
    // SAFETY: forwarded precondition.
    unsafe { std::slice::from_raw_parts(data, size) }.to_vec()
}

fn hint(ext: &str) -> Option<&str> {
    (!ext.is_empty()).then_some(ext)
}

/// `configure` for the run the host starts (`shared_host::start`): the same
/// entry the table carries.
pub(crate) fn configure_run(bgm_tracks: i32, se_voices: i32) {
    // SAFETY: the entry point takes no pointer.
    unsafe { configure(std::ptr::null_mut(), bgm_tracks, se_voices) };
}

unsafe extern "C" fn configure(_user: *mut c_void, bgm_tracks: c_int, se_voices: c_int) {
    // The track rules need the count before a mixer exists.
    let tracks = usize::try_from(bgm_tracks).unwrap_or(1).max(1);
    BGM_TRACKS.store(tracks, Ordering::Relaxed);
    guarded("configure", (), || {
        let rate = match open_device() {
            Ok(rate) => rate,
            Err(err) => {
                // The game still runs, silently.
                log(&format!("audio: {err}"));
                return;
            }
        };
        let config = MixerConfig {
            bgm_tracks: tracks,
            se_voices: usize::try_from(se_voices).unwrap_or(6).max(1),
        };
        let mut mixer = Mixer::new(rate, config);
        if let Some(preferences) = PREFERENCES.get() {
            mixer.set_group_volume(Group::Music, preferences.music);
            mixer.set_group_volume(Group::Effects, preferences.effects);
        }
        *MIXER.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(mixer);
        *SE_CACHE.lock().unwrap_or_else(|poison| poison.into_inner()) =
            Some(PcmCache::new(SE_CACHE_BYTES));
        log(&format!(
            "audio: Susanoo mixer at {rate} Hz ({} BGM tracks, {} SE voices)",
            config.bgm_tracks, config.se_voices
        ));
    });
}

unsafe extern "C" fn prepare(
    _user: *mut c_void,
    kind: c_int,
    track: c_int,
    key: *const c_char,
    volume: c_int,
    pitch: c_int,
) -> c_int {
    // SAFETY: the caller passes a valid C string.
    let key = unsafe { text(key) };
    guarded("prepare", 0, || {
        let Some(stream) = stream(kind, track) else {
            return 0;
        };
        let plan = mixer(|mixer| mixer.prepare_stream(stream, &key, volume, pitch));
        // Without a mixer there is nothing to start; skip reading the file.
        c_int::from(plan == Some(PlayPlan::NeedsSource))
    })
}

unsafe extern "C" fn start(
    _user: *mut c_void,
    kind: c_int,
    track: c_int,
    key: *const c_char,
    data: *const u8,
    size: usize,
    ext: *const c_char,
    volume: c_int,
    pitch: c_int,
    position: f64,
) {
    // SAFETY: the caller passes valid strings and `size` readable bytes.
    let (key, data, ext) = unsafe { (text(key), bytes(data, size), text(ext)) };
    guarded("start", (), || {
        let Some(stream) = stream(kind, track) else {
            return;
        };
        let looping = stream != Stream::Me;
        match decode::open(data, hint(&ext), looping, &midi()) {
            Ok(source) => {
                log(&format!(
                    "audio: {stream:?} {key} ({} Hz)",
                    source.sample_rate()
                ));
                mixer(|mixer| mixer.start_stream(stream, &key, source, volume, pitch, position));
            }
            Err(err) => {
                // Like upstream: the stream goes quiet, the game goes on.
                log(&format!("audio: cannot play {key}: {err}"));
                mixer(|mixer| mixer.stop_stream(stream));
            }
        }
    });
}

unsafe extern "C" fn stop(_user: *mut c_void, kind: c_int, track: c_int) {
    guarded("stop", (), || {
        if let Some(stream) = stream(kind, track) {
            mixer(|mixer| mixer.stop_stream(stream));
        }
    });
}

unsafe extern "C" fn fade(_user: *mut c_void, kind: c_int, track: c_int, ms: c_int) {
    guarded("fade", (), || {
        if let Some(stream) = stream(kind, track) {
            let ms = u32::try_from(ms).unwrap_or(0);
            mixer(|mixer| mixer.fade_stream(stream, ms));
        }
    });
}

unsafe extern "C" fn position(_user: *mut c_void, kind: c_int, track: c_int) -> f64 {
    guarded("position", 0.0, || {
        stream(kind, track)
            .and_then(|stream| mixer(|mixer| mixer.stream_position(stream)))
            .unwrap_or(0.0)
    })
}

unsafe extern "C" fn get_volume(_user: *mut c_void, kind: c_int, track: c_int) -> c_int {
    guarded("get_volume", 100, || {
        stream(kind, track)
            .and_then(|stream| mixer(|mixer| mixer.stream_volume(stream)))
            .unwrap_or(100)
    })
}

unsafe extern "C" fn set_volume(_user: *mut c_void, kind: c_int, track: c_int, volume: c_int) {
    guarded("set_volume", (), || {
        if let Some(stream) = stream(kind, track) {
            mixer(|mixer| mixer.set_stream_volume(stream, volume));
        }
    });
}

unsafe extern "C" fn se_cached(
    _user: *mut c_void,
    key: *const c_char,
    volume: c_int,
    pitch: c_int,
) -> c_int {
    // SAFETY: the caller passes a valid C string.
    let key = unsafe { text(key) };
    guarded("se_cached", 0, || {
        let cached = SE_CACHE
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .as_mut()
            .and_then(|cache| cache.get(&key));
        match cached {
            Some(pcm) => {
                mixer(|mixer| mixer.play_se(&key, pcm, volume, pitch));
                1
            }
            None => 0,
        }
    })
}

unsafe extern "C" fn se_play(
    _user: *mut c_void,
    key: *const c_char,
    data: *const u8,
    size: usize,
    ext: *const c_char,
    volume: c_int,
    pitch: c_int,
) {
    // SAFETY: the caller passes valid strings and `size` readable bytes.
    let (key, data, ext) = unsafe { (text(key), bytes(data, size), text(ext)) };
    guarded("se_play", (), || {
        match decode::decode_all(data, hint(&ext), &midi()) {
            Ok(pcm) => {
                let pcm = Arc::new(pcm);
                if let Some(cache) = SE_CACHE
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .as_mut()
                {
                    cache.insert(&key, Arc::clone(&pcm));
                }
                mixer(|mixer| mixer.play_se(&key, pcm, volume, pitch));
            }
            Err(err) => log(&format!("audio: cannot play {key}: {err}")),
        }
    });
}

unsafe extern "C" fn se_stop(_user: *mut c_void) {
    guarded("se_stop", (), || {
        mixer(Mixer::stop_se);
    });
}

unsafe extern "C" fn reset(_user: *mut c_void) {
    guarded("reset", (), || {
        mixer(Mixer::reset);
    });
}

/* ---- the rules of a call ----------------------------------------------- */

/// The BGM track count `configure` was given; at least one.
fn bgm_tracks() -> usize {
    BGM_TRACKS.load(Ordering::Relaxed).max(1)
}

/// `Audio::hostTrack`: the track a BGM call works on. RGSS3's -127 means every
/// track (`Ok(None)`), a negative index is track 0, and a track past the last
/// one is refused with the highest the host has.
fn bgm_track(track: c_int) -> Result<Option<usize>, c_int> {
    if track == ALL_TRACKS {
        return Ok(None);
    }
    let track = if track < 0 { 0 } else { track };
    let last = bgm_tracks() as c_int - 1;
    if track > last {
        return Err(last);
    }
    Ok(Some(track as usize))
}

/// The track a getter works on: -127 reads track 0, as `Audio::bgmGetVolume`
/// did, without the "every track" form the setters have.
fn bgm_track_or_first(track: c_int) -> Result<usize, c_int> {
    Ok(bgm_track(track)?.unwrap_or(0))
}

/// Applies `action` to every track the call names: one, or all of them for
/// RGSS3's -127 form.
fn each_bgm_track(track: c_int, action: impl Fn(usize)) -> Result<(), c_int> {
    match bgm_track(track)? {
        Some(track) => action(track),
        None => {
            for track in 0..bgm_tracks() {
                action(track);
            }
        }
    }
    Ok(())
}

/// What the engine does when the host cannot name a game file: nothing (the
/// engine reads it), nothing by that name (the engine throws), or these bytes.
enum Resolution {
    Bytes { data: Vec<u8>, ext: String },
    NoFile,
    NeedsFile,
}

/// The file a logical name resolves to, as `FileSystem::openRead` resolved it:
/// the name is normalised, the host's path cache says which files it can mean
/// (an extension aside, in tried order) and the search path opens the first of
/// them. A host without a path cache (the engine walks the folder itself) or a
/// file the host named but cannot open is left to the engine, so that its own
/// error reporting stays the one the game sees.
fn read_game_file(key: &CStr) -> Resolution {
    let name = game_name(key);
    let Some(pairs) = files::candidates_for(name.as_bytes()) else {
        return Resolution::NeedsFile;
    };
    let Some([path, ext]) = pairs.as_chunks::<2>().0.first() else {
        return Resolution::NoFile;
    };
    let Ok(path) = std::str::from_utf8(path) else {
        return Resolution::NeedsFile;
    };
    let opened = vfs_host::with(|vfs| vfs.open(path).ok())
        .map(|file| files::read_asset_strict(path, file?).ok());
    match opened {
        Some(Some(data)) => Resolution::Bytes {
            data,
            ext: String::from_utf8_lossy(ext).into_owned(),
        },
        // A file the host named cannot be opened, or there is no search path:
        // the engine reports that its own way. The engine stops at the same
        // candidate (`openRead` breaks out of its search on a failed open).
        Some(None) | None => Resolution::NeedsFile,
    }
}

/// A track as the `MkxpzHostAudio` entries take it.
fn as_track(track: usize) -> c_int {
    c_int::try_from(track).unwrap_or(0)
}

/// One `bgm/bgs/me_play`: the clamps, the "same clip is already playing"
/// decision the mixer makes, and the file, read here when the name resolves.
fn play_stream(
    kind: c_int,
    track: usize,
    key: &CStr,
    volume: c_int,
    pitch: c_int,
    pos: f64,
) -> c_int {
    let volume = volume.clamp(0, 100);
    let pitch = pitch.clamp(50, 150);
    // SAFETY: the arguments are the entries' own; the string is valid.
    let needs_source = unsafe {
        prepare(
            std::ptr::null_mut(),
            kind,
            as_track(track),
            key.as_ptr(),
            volume,
            pitch,
        )
    };
    if needs_source == 0 {
        return OK;
    }
    match read_game_file(key) {
        Resolution::Bytes { data, ext } => {
            let ext = CString::new(ext).unwrap_or_default();
            // SAFETY: as for prepare; the bytes live for the call.
            unsafe {
                start(
                    std::ptr::null_mut(),
                    kind,
                    as_track(track),
                    key.as_ptr(),
                    data.as_ptr(),
                    data.len(),
                    ext.as_ptr(),
                    volume,
                    pitch,
                    pos,
                )
            };
            OK
        }
        Resolution::NoFile => NO_FILE,
        Resolution::NeedsFile => NEEDS_FILE,
    }
}

/// One `se_play`: the clamps, the decoder cache (a hit plays from it) and the
/// file, read here when the name resolves.
fn play_sound(key: &CStr, volume: c_int, pitch: c_int) -> c_int {
    let volume = volume.clamp(0, 100);
    let pitch = pitch.clamp(50, 150);
    // SAFETY: the arguments are the entries' own; the string is valid.
    if unsafe { se_cached(std::ptr::null_mut(), key.as_ptr(), volume, pitch) } != 0 {
        return OK;
    }
    match read_game_file(key) {
        Resolution::Bytes { data, ext } => {
            let ext = CString::new(ext).unwrap_or_default();
            // SAFETY: as for se_cached; the bytes live for the call.
            unsafe {
                se_play(
                    std::ptr::null_mut(),
                    key.as_ptr(),
                    data.as_ptr(),
                    data.len(),
                    ext.as_ptr(),
                    volume,
                    pitch,
                )
            };
            OK
        }
        Resolution::NoFile => NO_FILE,
        Resolution::NeedsFile => NEEDS_FILE,
    }
}

/// Applies one call and says what happened (`MKXPZ_AUDIO_*`).
fn answer(call: &AudioCall, result: &mut AudioResult) -> c_int {
    /// The refusal every BGM op shares.
    fn refused(result: &mut AudioResult, last: c_int) -> c_int {
        result.max_track = last;
        NO_TRACK
    }

    match call.op {
        BGM_PLAY => {
            // SAFETY: the caller passes a valid C string or NULL.
            let key = unsafe { text(call.key) };
            let Ok(key) = CString::new(key) else {
                return OK;
            };
            let track = match bgm_track(call.track) {
                Ok(Some(track)) => track,
                Ok(None) => {
                    // RGSS3's "every track": the others stop, track 0 plays.
                    for other in 1..bgm_tracks() {
                        // SAFETY: the entries take plain numbers.
                        unsafe { stop(std::ptr::null_mut(), 0, as_track(other)) };
                    }
                    0
                }
                Err(last) => return refused(result, last),
            };
            result.number = as_track(track);
            play_stream(0, track, &key, call.volume, call.pitch, call.pos)
        }
        BGM_STOP => match each_bgm_track(call.track, |track| {
            // SAFETY: the entries take plain numbers.
            unsafe { stop(std::ptr::null_mut(), 0, as_track(track)) }
        }) {
            Ok(()) => OK,
            Err(last) => refused(result, last),
        },
        BGM_FADE => match each_bgm_track(call.track, |track| {
            // SAFETY: the entries take plain numbers.
            unsafe { fade(std::ptr::null_mut(), 0, as_track(track), call.ms) }
        }) {
            Ok(()) => OK,
            Err(last) => refused(result, last),
        },
        BGM_VOLUME => match bgm_track_or_first(call.track) {
            Ok(track) => {
                // SAFETY: the entries take plain numbers.
                result.number = unsafe { get_volume(std::ptr::null_mut(), 0, as_track(track)) };
                OK
            }
            Err(last) => refused(result, last),
        },
        BGM_SET_VOLUME => match each_bgm_track(call.track, |track| {
            // SAFETY: the entries take plain numbers.
            unsafe { set_volume(std::ptr::null_mut(), 0, as_track(track), call.volume) }
        }) {
            Ok(()) => OK,
            Err(last) => refused(result, last),
        },
        BGM_POSITION => match bgm_track(call.track) {
            Ok(track) => {
                // SAFETY: the entries take plain numbers.
                result.value =
                    unsafe { position(std::ptr::null_mut(), 0, as_track(track.unwrap_or(0))) };
                OK
            }
            Err(last) => refused(result, last),
        },
        BGS_PLAY => {
            // SAFETY: the caller passes a valid C string or NULL.
            let key = unsafe { text(call.key) };
            let Ok(key) = CString::new(key) else {
                return OK;
            };
            play_stream(1, 0, &key, call.volume, call.pitch, call.pos)
        }
        BGS_STOP => {
            // SAFETY: the entries take plain numbers.
            unsafe { stop(std::ptr::null_mut(), 1, 0) };
            OK
        }
        BGS_FADE => {
            // SAFETY: the entries take plain numbers.
            unsafe { fade(std::ptr::null_mut(), 1, 0, call.ms) };
            OK
        }
        BGS_POSITION => {
            // SAFETY: the entries take plain numbers.
            result.value = unsafe { position(std::ptr::null_mut(), 1, 0) };
            OK
        }
        ME_PLAY => {
            // SAFETY: the caller passes a valid C string or NULL.
            let key = unsafe { text(call.key) };
            let Ok(key) = CString::new(key) else {
                return OK;
            };
            play_stream(2, 0, &key, call.volume, call.pitch, call.pos)
        }
        ME_STOP => {
            // SAFETY: the entries take plain numbers.
            unsafe { stop(std::ptr::null_mut(), 2, 0) };
            OK
        }
        ME_FADE => {
            // SAFETY: the entries take plain numbers.
            unsafe { fade(std::ptr::null_mut(), 2, 0, call.ms) };
            OK
        }
        SE_PLAY => {
            // SAFETY: the caller passes a valid C string or NULL.
            let key = unsafe { text(call.key) };
            let Ok(key) = CString::new(key) else {
                return OK;
            };
            play_sound(&key, call.volume, call.pitch)
        }
        SE_STOP => {
            // SAFETY: the entry takes no argument.
            unsafe { se_stop(std::ptr::null_mut()) };
            OK
        }
        RESET => {
            // SAFETY: the entry takes no argument.
            unsafe { reset(std::ptr::null_mut()) };
            OK
        }
        _ => OK,
    }
}

/// `MkxpzHostAudio::call`: one Audio call, with the RGSS rules applied here.
///
/// # Safety
/// `call` is a readable `MkxpzAudioCall` and `result` a writable
/// `MkxpzAudioResult` for the call.
unsafe extern "C" fn call(
    _user: *mut c_void,
    call: *const AudioCall,
    result: *mut AudioResult,
) -> c_int {
    if call.is_null() || result.is_null() {
        return OK;
    }
    // SAFETY: forwarded precondition.
    let (call, result) = unsafe { (&*call, &mut *result) };
    *result = AudioResult::default();
    guarded("call", OK, || answer(call, result))
}

/// Starts the movie soundtrack: `rate` Hz, `channels` interleaved channels,
/// `volume` a percentage. Called by the ABI and by the movie player.
pub(crate) fn movie_start(rate: i32, channels: i32, volume: i32) {
    guarded("movie_start", (), || {
        let rate = u32::try_from(rate).unwrap_or(44_100);
        let channels = usize::try_from(channels).unwrap_or(2).max(1);
        let (feed, source) = Feed::new(rate);
        log(&format!(
            "audio: Movie soundtrack ({rate} Hz, {channels} channels)"
        ));
        mixer(|mixer| {
            mixer.start_stream(Stream::Movie, "movie", Box::new(source), volume, 100, 0.0)
        });
        *MOVIE.lock().unwrap_or_else(|poison| poison.into_inner()) = Some((feed, channels));
    });
}

/// Queues `frames` interleaved frames of the movie soundtrack.
pub(crate) fn movie_queue(samples: &[f32], channels: usize) {
    if samples.is_empty() || channels == 0 {
        return;
    }
    guarded("movie_queue", (), || {
        let guard = MOVIE.lock().unwrap_or_else(|poison| poison.into_inner());
        let Some((feed, _)) = guard.as_ref() else {
            return;
        };
        feed.push(&to_stereo(samples, channels));
    });
}

unsafe extern "C" fn movie_start_entry(
    _user: *mut c_void,
    rate: c_int,
    channels: c_int,
    volume: c_int,
) {
    movie_start(rate, channels, volume);
}

unsafe extern "C" fn movie_queue_entry(_user: *mut c_void, samples: *const f32, frames: c_int) {
    let Ok(frames) = usize::try_from(frames) else {
        return;
    };
    if samples.is_null() || frames == 0 {
        return;
    }
    let channels = MOVIE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .as_ref()
        .map_or(0, |(_, channels)| *channels);
    if channels == 0 {
        return;
    }
    // SAFETY: the caller passes `frames * channels` readable samples.
    let samples = unsafe { std::slice::from_raw_parts(samples, frames * channels) };
    movie_queue(samples, channels);
}

/// Frames the soundtrack has queued and the mixer has not played yet.
pub(crate) fn movie_queued() -> i32 {
    guarded("movie_queued", 0, || {
        MOVIE
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .as_ref()
            .map_or(0, |(feed, _)| {
                c_int::try_from(feed.queued_frames()).unwrap_or(c_int::MAX)
            })
    })
}

/// Stops the movie soundtrack and closes its feed.
pub(crate) fn movie_stop() {
    guarded("movie_stop", (), || {
        if let Some((feed, _)) = MOVIE
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
        {
            feed.close();
        }
        mixer(|mixer| mixer.stop_stream(Stream::Movie));
    });
}

unsafe extern "C" fn movie_queued_entry(_user: *mut c_void) -> c_int {
    movie_queued()
}

unsafe extern "C" fn movie_stop_entry(_user: *mut c_void) {
    movie_stop();
}

/// Interleaved samples with `channels` per frame as interleaved stereo:
/// mono is doubled, extra channels beyond the front pair are dropped.
fn to_stereo(samples: &[f32], channels: usize) -> Vec<f32> {
    match channels {
        2 => samples.to_vec(),
        1 => samples
            .iter()
            .flat_map(|sample| [*sample, *sample])
            .collect(),
        _ => samples
            .chunks_exact(channels)
            .flat_map(|frame| [frame[0], frame[1]])
            .collect(),
    }
}

// --- The Audio object --------------------------------------------------------
//
// The engine's `Audio` class, as the Ruby Audio methods call it. It was
// runtime/mkxp-z/src/audio/audio-host.cpp until wave 4 of docs/cpp-free.md: every
// method is one or two `call`s, a file the host could not resolve is read the
// way `FileSystem::openRead` read it, and a failed call raises the exception the
// binding always raised, with the same message. The state is the mixer's, as
// before; the only state here is the last error, which the binding reads.

/// The status a failed call returns: `1 + RbException` (susanoo-ruby
/// status.rs), for the exceptions the object raises.
const RAISE_PHYSFS: c_int = 1 + 2;
const RAISE_HOST: c_int = 1 + 4;
const RAISE_NO_FILE: c_int = 1 + 5;

/// A failed call: the status the binding raises with, and its message.
struct Failure {
    status: c_int,
    message: String,
}

type Outcome<T> = Result<T, Failure>;

/// The message of the last failed call (`error` in the binding's table).
static LAST_ERROR: Mutex<Option<CString>> = Mutex::new(None);

/// The file name the way `FileSystem::normalize(name, false, false)` made it.
fn game_name(key: &CStr) -> String {
    crate::files::game_name(&key.to_string_lossy())
}

/// `makeCall`: a call with the fields the op does not use left zero.
fn plain(op: c_int, track: c_int) -> AudioCall {
    AudioCall {
        op,
        track,
        volume: 0,
        pitch: 0,
        ms: 0,
        pos: 0.0,
        key: std::ptr::null(),
    }
}

/// `apply`: runs one call and raises what the Audio class raised for it.
fn apply(request: &AudioCall) -> Outcome<(c_int, AudioResult)> {
    let mut result = AudioResult::default();
    // SAFETY: both are the object's own, valid for the call.
    let status = unsafe { call(std::ptr::null_mut(), request, &mut result) };
    if status == NO_TRACK {
        return Err(Failure {
            status: RAISE_HOST,
            message: format!(
                "requested BGM track {} out of range (max: {})",
                request.track, result.max_track
            ),
        });
    }
    if status == NO_FILE {
        // SAFETY: the key is the object's own C string, or NULL.
        let key = unsafe { text(request.key) };
        return Err(Failure {
            status: RAISE_NO_FILE,
            message: key,
        });
    }
    Ok((status, result))
}

/// `FileSystem::openRead` for the object: the file `key` resolves to and its
/// extension, read whole. The first candidate the host names is the one read;
/// a candidate that cannot be opened raises PhysFS's error, and a name with no
/// candidate raises the no-file error the engine raised.
fn engine_open(key: &CStr) -> Outcome<(Vec<u8>, CString)> {
    let name = game_name(key);
    let Some(pairs) = files::candidates_for(name.as_bytes()) else {
        return Err(Failure {
            status: RAISE_HOST,
            message: "The host has no file candidates".into(),
        });
    };
    // The pairs are (path, extension), flattened: the first one is tried.
    let Some([path, ext]) = pairs.as_chunks::<2>().0.first() else {
        return Err(Failure {
            status: RAISE_NO_FILE,
            message: key.to_string_lossy().into_owned(),
        });
    };
    match vfs_host::read_whole(path) {
        Ok(data) => Ok((data, CString::new(ext.as_slice()).unwrap_or_default())),
        Err(code) => Err(Failure {
            status: RAISE_PHYSFS,
            message: format!("PhysFS: {}", vfs_host::error_text(code)),
        }),
    }
}

/// `enginePlay`: a play the host could not read the file for. The engine asks
/// `prepare` again (as it always did), reads the file and starts it.
fn engine_play(
    stream: c_int,
    track: c_int,
    key: &CStr,
    volume: c_int,
    pitch: c_int,
    pos: f64,
) -> Outcome<()> {
    let volume = volume.clamp(0, 100);
    let pitch = pitch.clamp(50, 150);
    // SAFETY: the key is valid for the call.
    let needs_source = unsafe {
        prepare(
            std::ptr::null_mut(),
            stream,
            track,
            key.as_ptr(),
            volume,
            pitch,
        )
    };
    if needs_source == 0 {
        return Ok(());
    }
    let (data, ext) = engine_open(key)?;
    // SAFETY: the bytes and the strings live for the call.
    unsafe {
        start(
            std::ptr::null_mut(),
            stream,
            track,
            key.as_ptr(),
            data.as_ptr(),
            data.len(),
            ext.as_ptr(),
            volume,
            pitch,
            pos,
        )
    };
    Ok(())
}

/// `playStream`: bgm/bgs/me_play. The host plays what it can resolve; the rest
/// is read here.
fn object_play_stream(stream: c_int, request: &AudioCall, key: &CStr) -> Outcome<()> {
    let (status, result) = apply(request)?;
    if status != NEEDS_FILE {
        return Ok(());
    }
    engine_play(
        stream,
        result.number,
        key,
        request.volume,
        request.pitch,
        request.pos,
    )
}

/// `playSound`: se_play, for a sound the host cannot resolve.
fn object_play_sound(request: &AudioCall, key: &CStr) -> Outcome<()> {
    let (status, _) = apply(request)?;
    if status != NEEDS_FILE {
        return Ok(());
    }
    let volume = request.volume.clamp(0, 100);
    let pitch = request.pitch.clamp(50, 150);
    let (data, ext) = engine_open(key)?;
    // SAFETY: the bytes and the strings live for the call.
    unsafe {
        se_play(
            std::ptr::null_mut(),
            key.as_ptr(),
            data.as_ptr(),
            data.len(),
            ext.as_ptr(),
            volume,
            pitch,
        )
    };
    Ok(())
}

/// The object's methods, one per Ruby Audio method (`Audio::bgmPlay` and so on).
mod object {
    use super::*;

    pub fn bgm_play(
        key: &CStr,
        volume: c_int,
        pitch: c_int,
        pos: f64,
        track: c_int,
    ) -> Outcome<()> {
        let mut request = plain(BGM_PLAY, track);
        request.key = key.as_ptr();
        request.volume = volume;
        request.pitch = pitch;
        request.pos = pos;
        object_play_stream(0, &request, key)
    }

    pub fn bgm_stop(track: c_int) -> Outcome<()> {
        apply(&plain(BGM_STOP, track)).map(drop)
    }

    pub fn bgm_fade(ms: c_int, track: c_int) -> Outcome<()> {
        let mut request = plain(BGM_FADE, track);
        request.ms = ms;
        apply(&request).map(drop)
    }

    pub fn bgm_volume(track: c_int) -> Outcome<c_int> {
        apply(&plain(BGM_VOLUME, track)).map(|(_, result)| result.number)
    }

    pub fn bgm_set_volume(volume: c_int, track: c_int) -> Outcome<()> {
        let mut request = plain(BGM_SET_VOLUME, track);
        request.volume = volume;
        apply(&request).map(drop)
    }

    pub fn bgm_pos(track: c_int) -> Outcome<f64> {
        apply(&plain(BGM_POSITION, track)).map(|(_, result)| result.value)
    }

    pub fn bgs_play(key: &CStr, volume: c_int, pitch: c_int, pos: f64) -> Outcome<()> {
        let mut request = plain(BGS_PLAY, 0);
        request.key = key.as_ptr();
        request.volume = volume;
        request.pitch = pitch;
        request.pos = pos;
        object_play_stream(1, &request, key)
    }

    pub fn bgs_stop() -> Outcome<()> {
        apply(&plain(BGS_STOP, 0)).map(drop)
    }

    pub fn bgs_fade(ms: c_int) -> Outcome<()> {
        let mut request = plain(BGS_FADE, 0);
        request.ms = ms;
        apply(&request).map(drop)
    }

    pub fn bgs_pos() -> Outcome<f64> {
        apply(&plain(BGS_POSITION, 0)).map(|(_, result)| result.value)
    }

    pub fn me_play(key: &CStr, volume: c_int, pitch: c_int) -> Outcome<()> {
        let mut request = plain(ME_PLAY, 0);
        request.key = key.as_ptr();
        request.volume = volume;
        request.pitch = pitch;
        object_play_stream(2, &request, key)
    }

    pub fn me_stop() -> Outcome<()> {
        apply(&plain(ME_STOP, 0)).map(drop)
    }

    pub fn me_fade(ms: c_int) -> Outcome<()> {
        let mut request = plain(ME_FADE, 0);
        request.ms = ms;
        apply(&request).map(drop)
    }

    pub fn se_play(key: &CStr, volume: c_int, pitch: c_int) -> Outcome<()> {
        let mut request = plain(SE_PLAY, 0);
        request.key = key.as_ptr();
        request.volume = volume;
        request.pitch = pitch;
        object_play_sound(&request, key)
    }

    pub fn se_stop() -> Outcome<()> {
        apply(&plain(SE_STOP, 0)).map(drop)
    }

    pub fn reset() -> Outcome<()> {
        apply(&plain(RESET, 0)).map(drop)
    }
}

/// Stores a failed call's message for `error` and returns its status; a
/// finished call hands its value to `out` and returns 0.
fn settle<T>(outcome: Outcome<T>, out: impl FnOnce(T)) -> c_int {
    match outcome {
        Ok(value) => {
            out(value);
            OK
        }
        Err(failure) => {
            let message = CString::new(failure.message).unwrap_or_default();
            *LAST_ERROR
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()) = Some(message);
            failure.status
        }
    }
}

/// A name the binding passed (NUL-terminated, or NULL), copied out.
///
/// # Safety
/// `name` must be NULL or a valid C string for the duration of the call.
unsafe fn key_of(name: *const c_char) -> CString {
    if name.is_null() {
        return CString::default();
    }
    // SAFETY: forwarded precondition.
    unsafe { CStr::from_ptr(name) }.to_owned()
}

unsafe extern "C" fn bgm_play_entry(
    name: *const c_char,
    volume: c_int,
    pitch: c_int,
    pos: f64,
    track: c_int,
) -> c_int {
    // SAFETY: forwarded precondition.
    let key = unsafe { key_of(name) };
    settle(object::bgm_play(&key, volume, pitch, pos, track), |()| {})
}

unsafe extern "C" fn bgm_stop_entry(track: c_int) -> c_int {
    settle(object::bgm_stop(track), |()| {})
}

unsafe extern "C" fn bgm_fade_entry(ms: c_int, track: c_int) -> c_int {
    settle(object::bgm_fade(ms, track), |()| {})
}

unsafe extern "C" fn bgm_volume_entry(track: c_int, volume: *mut c_int) -> c_int {
    settle(object::bgm_volume(track), |value| {
        // SAFETY: the binding passes a writable int.
        unsafe { *volume = value }
    })
}

unsafe extern "C" fn bgm_set_volume_entry(volume: c_int, track: c_int) -> c_int {
    settle(object::bgm_set_volume(volume, track), |()| {})
}

unsafe extern "C" fn bgm_pos_entry(track: c_int, pos: *mut f64) -> c_int {
    settle(object::bgm_pos(track), |value| {
        // SAFETY: the binding passes a writable double.
        unsafe { *pos = value }
    })
}

unsafe extern "C" fn bgs_play_entry(
    name: *const c_char,
    volume: c_int,
    pitch: c_int,
    pos: f64,
) -> c_int {
    // SAFETY: forwarded precondition.
    let key = unsafe { key_of(name) };
    settle(object::bgs_play(&key, volume, pitch, pos), |()| {})
}

unsafe extern "C" fn bgs_stop_entry() -> c_int {
    settle(object::bgs_stop(), |()| {})
}

unsafe extern "C" fn bgs_fade_entry(ms: c_int) -> c_int {
    settle(object::bgs_fade(ms), |()| {})
}

unsafe extern "C" fn bgs_pos_entry(pos: *mut f64) -> c_int {
    settle(object::bgs_pos(), |value| {
        // SAFETY: the binding passes a writable double.
        unsafe { *pos = value }
    })
}

unsafe extern "C" fn me_play_entry(name: *const c_char, volume: c_int, pitch: c_int) -> c_int {
    // SAFETY: forwarded precondition.
    let key = unsafe { key_of(name) };
    settle(object::me_play(&key, volume, pitch), |()| {})
}

unsafe extern "C" fn me_stop_entry() -> c_int {
    settle(object::me_stop(), |()| {})
}

unsafe extern "C" fn me_fade_entry(ms: c_int) -> c_int {
    settle(object::me_fade(ms), |()| {})
}

unsafe extern "C" fn se_play_entry(name: *const c_char, volume: c_int, pitch: c_int) -> c_int {
    // SAFETY: forwarded precondition.
    let key = unsafe { key_of(name) };
    settle(object::se_play(&key, volume, pitch), |()| {})
}

unsafe extern "C" fn se_stop_entry() -> c_int {
    settle(object::se_stop(), |()| {})
}

/// `setupMidi`: the host loads its own SoundFont, so there is nothing to do.
unsafe extern "C" fn setup_midi_entry() -> c_int {
    OK
}

unsafe extern "C" fn reset_entry() -> c_int {
    settle(object::reset(), |()| {})
}

unsafe extern "C" fn error_entry() -> *const c_char {
    let guard = LAST_ERROR
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    match guard.as_ref() {
        Some(message) => message.as_ptr(),
        None => c"".as_ptr(),
    }
}

/// The table the Ruby Audio module is defined over (susanoo-ruby's `audio.rs`),
/// in the order of its `EngineAudio` fields.
pub static RUBY_TABLE: susanoo_ruby::audio::EngineAudio = susanoo_ruby::audio::EngineAudio {
    bgm_play: bgm_play_entry,
    bgm_stop: bgm_stop_entry,
    bgm_fade: bgm_fade_entry,
    bgm_volume: bgm_volume_entry,
    bgm_set_volume: bgm_set_volume_entry,
    bgm_pos: bgm_pos_entry,
    bgs_play: bgs_play_entry,
    bgs_stop: bgs_stop_entry,
    bgs_fade: bgs_fade_entry,
    bgs_pos: bgs_pos_entry,
    me_play: me_play_entry,
    me_stop: me_stop_entry,
    me_fade: me_fade_entry,
    se_play: se_play_entry,
    se_stop: se_stop_entry,
    setup_midi: setup_midi_entry,
    reset: reset_entry,
    error: error_entry,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_renders_silence_without_a_mixer() {
        let slot = Mutex::new(None);
        let mut out = [0.5f32; 8];
        fill(&slot, &mut out);
        assert!(out.iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn callback_renders_a_live_mixer() {
        let slot = Mutex::new(Some(Mixer::new(
            48_000,
            MixerConfig {
                bgm_tracks: 1,
                se_voices: 1,
            },
        )));
        let (feed, source) = Feed::new(48_000);
        slot.lock().unwrap().as_mut().expect("mixer").start_stream(
            Stream::Movie,
            "test",
            Box::new(source),
            100,
            100,
            0.0,
        );
        feed.push(&[0.25f32; 2 * 480]);
        let mut out = [0.0f32; 2 * 480];
        fill(&slot, &mut out);
        assert!(out.iter().any(|sample| sample.abs() > 1e-4));
    }

    #[test]
    fn the_pause_freezes_the_mix_instead_of_muting_it() {
        // A real mixer with a fed stream: `Audio.bgm_pos` is the mixer's own
        // position, and a pause must leave it where the listener was rather than
        // run the stream on in silence.
        let slot = Mutex::new(Some(Mixer::new(
            48_000,
            MixerConfig {
                bgm_tracks: 1,
                se_voices: 1,
            },
        )));
        let (feed, source) = Feed::new(48_000);
        slot.lock().unwrap().as_mut().expect("mixer").start_stream(
            Stream::Movie,
            "test",
            Box::new(source),
            100,
            100,
            0.0,
        );
        feed.push(&[0.25f32; 2 * 48_000]);
        let position = |slot: &Mutex<Option<Mixer>>| {
            slot.lock()
                .unwrap()
                .as_ref()
                .expect("mixer")
                .stream_position(Stream::Movie)
        };

        // Running: the position follows the samples the callback rendered.
        let mut out = [0.0f32; 2 * 4_800];
        fill(&slot, &mut out);
        let playing = position(&slot);
        assert!(playing > 0.09, "the mix advanced: {playing}");
        assert!(out.iter().any(|sample| sample.abs() > 1e-4));

        // Paused: silence, and the position stands still — the mixer is not
        // rendered at all, not merely turned down.
        crate::pause::set_host_pause(true);
        for _ in 0..3 {
            let mut paused = [0.5f32; 2 * 4_800];
            fill(&slot, &mut paused);
            assert!(
                paused.iter().all(|sample| *sample == 0.0),
                "the callback feeds the device silence"
            );
        }
        assert_eq!(position(&slot), playing, "the position moved while paused");

        // Continuing picks the mix up where it stopped.
        crate::pause::set_host_pause(false);
        fill(&slot, &mut out);
        assert!(position(&slot) > playing, "the mix continues from there");
    }

    #[test]
    fn device_channels_map_from_stereo() {
        let stereo = [0.2f32, 0.4, 0.6, 0.8];
        let mut mono = [0.0f32; 2];
        map_frames(&stereo, &mut mono, 1, 0.0, |sample| sample);
        for (got, want) in mono.iter().zip([0.3f32, 0.7]) {
            assert!((got - want).abs() < 1e-6, "{got} != {want}");
        }
        let mut quad = [9.0f32; 8];
        map_frames(&stereo, &mut quad, 4, 0.0, |sample| sample);
        assert_eq!(quad, [0.2, 0.4, 0.0, 0.0, 0.6, 0.8, 0.0, 0.0]);
    }

    #[test]
    fn the_default_bank_loads() {
        // The desktop half of `install`: with no file in Settings the bundled
        // bank is resolved and parsed. Outside the devshell (no
        // `SUSANOO_SOUNDFONT`, no system bank) there is nothing to check.
        let Some(source) = soundfont::resolve(None) else {
            eprintln!("no bundled SoundFont: skipping");
            return;
        };
        assert_eq!(source.kind(), "bundled");
        let font = load(&source).expect("the bundled bank parses");
        assert!(!font.get_presets().is_empty(), "the bank has no presets");
    }

    #[test]
    fn movie_samples_become_stereo() {
        assert_eq!(to_stereo(&[0.1, 0.2], 1), [0.1, 0.1, 0.2, 0.2]);
        assert_eq!(to_stereo(&[0.1, 0.2], 2), [0.1, 0.2]);
        assert_eq!(
            to_stereo(&[0.1, 0.2, 0.3, 0.4, 0.5, 0.6], 3),
            [0.1, 0.2, 0.4, 0.5]
        );
    }

    #[test]
    fn streams_map_like_the_header() {
        assert_eq!(stream(0, 2), Some(Stream::Bgm(2)));
        assert_eq!(stream(0, -1), Some(Stream::Bgm(0)));
        assert_eq!(stream(1, 5), Some(Stream::Bgs));
        assert_eq!(stream(2, 0), Some(Stream::Me));
        assert_eq!(stream(3, 0), None);
    }
}
