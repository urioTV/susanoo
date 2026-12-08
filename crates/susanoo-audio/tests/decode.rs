use std::sync::Arc;
use susanoo_audio::{
    decode::{self, DecodeError, MidiSettings, PcmCache},
    source::{Pcm, Source},
};
const MONO: &[u8] = include_bytes!("fixtures/mono.ogg");
const STEREO: &[u8] = include_bytes!("fixtures/stereo.ogg");
const LOOP: &[u8] = include_bytes!("fixtures/loop.ogg");
const MP3: &[u8] = include_bytes!("fixtures/tone.mp3");
const WAV: &[u8] = include_bytes!("fixtures/tone.wav");
const FLOAT: &[u8] = include_bytes!("fixtures/float.wav");
fn settings() -> MidiSettings {
    MidiSettings::default()
}
fn drain(source: &mut dyn Source) -> usize {
    let mut total = 0;
    let mut buf = [0.0; 1024];
    loop {
        let n = source.read(&mut buf);
        total += n;
        if n == 0 {
            break;
        }
    }
    total
}
#[test]
fn formats_decode_and_detect_content_over_wrong_hint() {
    for (bytes, hint, rate) in [
        (MONO, "wav", 22050),
        (MP3, "wav", 22050),
        (WAV, "ogg", 22050),
        (FLOAT, "mp3", 22050),
        (STEREO, "ogg", 44100),
    ] {
        let mut s = decode::open(bytes.to_vec(), Some(hint), false, &settings()).unwrap();
        assert_eq!(s.sample_rate(), rate);
        let n = drain(s.as_mut());
        assert!(n > rate as usize / 5 && n < rate as usize / 2);
    }
}
#[test]
fn mono_duplicates_and_decode_all_is_complete() {
    let pcm = decode::decode_all(MONO.to_vec(), None, &settings()).unwrap();
    assert_eq!(pcm.rate, 22050);
    assert!(pcm.frames() > 5000);
    assert!(pcm.samples.as_chunks::<2>().0.iter().all(|p| p[0] == p[1]));
}
#[test]
fn one_shot_ends_and_looping_fills() {
    let mut once = decode::open(MONO.to_vec(), None, false, &settings()).unwrap();
    assert!(drain(once.as_mut()) > 0);
    let mut looped = decode::open(MONO.to_vec(), None, true, &settings()).unwrap();
    let mut out = [0.0; 4096];
    assert_eq!(looped.read(&mut out), 2048);
    assert_eq!(looped.read(&mut out), 2048);
}
#[test]
fn ogg_loop_comments_wrap_at_requested_frame() {
    let mut s = decode::open(LOOP.to_vec(), Some("ogg"), true, &settings()).unwrap();
    let mut out = vec![0.0; 6000];
    s.read(&mut out);
    assert!(
        (s.position() - 1000.0 / 22050.0).abs() < 0.002,
        "pos {}",
        s.position()
    );
}
#[test]
fn seek_position_and_garbage() {
    let mut s = decode::open(MONO.to_vec(), None, false, &settings()).unwrap();
    s.seek(0.1);
    assert!((s.position() - 0.1).abs() < 0.002);
    assert!(decode::open(vec![1, 2, 3, 4], None, false, &settings()).is_err());
}
#[test]
fn midi_without_font_is_error() {
    let bytes = b"MThd\x00\x00\x00\x06\x00\x00\x00\x01\x00\x60MTrk\x00\x00\x00\x04\x00\xff\x2f\x00";
    assert!(matches!(
        decode::open(bytes.to_vec(), Some("mid"), false, &settings()),
        Err(DecodeError::NoSoundFont)
    ));
}
#[test]
fn pcm_cache_lru_and_oversized_clip() {
    let clip = |x| {
        Arc::new(Pcm {
            rate: 10,
            samples: vec![x; 4],
        })
    };
    let mut c = PcmCache::new(32);
    c.insert("a", clip(1.));
    c.insert("b", clip(2.));
    c.get("a");
    c.insert("c", clip(3.));
    assert!(c.get("b").is_none());
    assert!(c.get("a").is_some());
    let mut d = PcmCache::new(1);
    d.insert("big", clip(0.));
    assert!(d.get("big").is_some());
}

/// One note, one second at 96 ticks per quarter note: the MIDI the decoder has
/// to render through a bank.
const ONE_NOTE: &[u8] =
    b"MThd\x00\x00\x00\x06\x00\x00\x00\x01\x00\x60MTrk\x00\x00\x00\x0c\x00\x90\x3c\x64\x60\x80\x3c\x00\x00\xff\x2f\x00";

/// The bank the devshell provides (`SUSANOO_SOUNDFONT`); absent outside it.
fn bundled_bank() -> Option<Vec<u8>> {
    std::env::var("SUSANOO_SOUNDFONT")
        .ok()
        .and_then(|path| match std::fs::read(&path) {
            Ok(bytes) => Some(bytes),
            Err(err) => {
                eprintln!("SUSANOO_SOUNDFONT={path}: {err}");
                None
            }
        })
}

#[test]
fn a_bank_loaded_from_bytes_renders_midi_audibly() {
    let Some(bytes) = bundled_bank() else {
        eprintln!("SUSANOO_SOUNDFONT not set: skipping the bundled-bank MIDI check");
        return;
    };
    let font = decode::load_soundfont(&bytes).unwrap();
    assert!(!font.get_presets().is_empty(), "the bank has no presets");

    let cfg = MidiSettings {
        soundfont: Some(font),
    };
    let mut source = decode::open(ONE_NOTE.to_vec(), None, false, &cfg).unwrap();
    let mut audio = [0.0f32; 8192];
    let frames = source.read(&mut audio);
    assert!(frames > 0, "the sequencer produced no frames");
    assert!(
        audio[..frames * 2].iter().any(|sample| sample.abs() > 1e-4),
        "the bank rendered silence"
    );
}

#[test]
fn garbage_is_not_a_bank() {
    assert!(decode::load_soundfont(&[0u8; 64]).is_err());
}

#[test]
fn an_ogg_loop_keeps_wrapping_to_its_loop_start() {
    // LOOPSTART=1000, LOOPLENGTH=2000 at 22050 Hz: the play position must stay
    // inside 1000..3000 frames however many times it wraps. A first version
    // counted frames from the seek target, drifted, and fell back to frame 0
    // on the second wrap.
    let mut looped = decode::open(LOOP.to_vec(), Some("ogg"), true, &settings()).unwrap();
    let rate = f64::from(looped.sample_rate());
    let mut buf = [0.0; 2 * 250];
    let mut wraps = 0;
    let mut last = 0.0;
    for _ in 0..200 {
        assert_eq!(looped.read(&mut buf), 250);
        let frame = looped.position() * rate;
        if frame < last {
            wraps += 1;
            assert!((frame - 1000.0).abs() < 300.0, "wrapped to frame {frame}");
        }
        if wraps > 0 {
            assert!(
                (900.0..=3100.0).contains(&frame),
                "outside the loop: {frame}"
            );
        }
        last = frame;
    }
    assert!(wraps >= 5, "only {wraps} wraps");
}
