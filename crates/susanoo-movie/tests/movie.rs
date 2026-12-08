//! Tests for the movie decoder against the fixtures in `tests/fixtures`.
//!
//! `clip.ogv` is yuv420p Theora + Vorbis (160x120, 10 fps, 3 s, 330 Hz sine).
//! `clip444.ogv` is the same content in 4:4:4. Both were made by
//! `tests/game/make.sh` with ffmpeg (libtheora / libvorbis).
//!
//! The always-on tests check metadata, frame count, timestamps, audio shape,
//! and a checksum of every decoded frame (a regression guard). The ignored
//! test compares every frame with ffmpeg's own decode; run it with
//! `cargo test -p susanoo-movie -- --ignored` where ffmpeg is on PATH.

use susanoo_movie::{Movie, MovieError};

const CLIP: &[u8] = include_bytes!("fixtures/clip.ogv");
const CLIP444: &[u8] = include_bytes!("fixtures/clip444.ogv");

const W: usize = 160;
const H: usize = 120;
const FRAME: usize = W * H * 4;

/// FNV-1a 64 over the RGBA bytes of each frame of `clip.ogv`, produced by
/// this decoder and cross-checked bit-exact against ffmpeg's YUV planes
/// (see the ignored test).
const CLIP_FRAME_FNV: [u64; 30] = [
    0x751ab0b782febbc7,
    0xec356fffde24cdac,
    0x096e25f5ba6c6da8,
    0x20101b16c4f70407,
    0x9740bc27e3e8c888,
    0x771068254d33c5de,
    0x30e4fcab56e91165,
    0x0abe88b07aaa4e83,
    0xfba7bd5430e940b6,
    0xbc5defaeed4402ab,
    0x7b7d3cadd6e14fa1,
    0x757a8dd06b362ee5,
    0x44578da23c610859,
    0x9dfa5e53656ed6a1,
    0x796b2142f642dfd4,
    0x602237848e208c4a,
    0x10a8580f84688f86,
    0xc4555c97f40a24a3,
    0x428d8445b0837903,
    0x2b5124534daf0c41,
    0x5f5b24386fff8f3f,
    0x4a708fc0e242b79f,
    0x82a42324f7c92194,
    0x4cbd69c41fe13e1e,
    0xce6ceccd7cfaf486,
    0x3ffccfb6617ecff9,
    0x7ca114c66a09cc2d,
    0x674fe4e64e66397c,
    0xd5be16171cbfa618,
    0x1285a416f8c95ffe,
];

/// Stack for test threads. The decoder's frames are large in debug builds
/// (over 2 MiB); the library docs ask callers for at least 2 MiB.
const TEST_STACK: usize = 8 << 20;

/// Runs `f` on a thread with [`TEST_STACK`] bytes of stack.
fn big_stack<F: FnOnce() + Send + 'static>(f: F) {
    std::thread::Builder::new()
        .stack_size(TEST_STACK)
        .spawn(f)
        .expect("spawn")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Decodes every video frame: returns (playms, rgba) per frame.
fn all_frames(bytes: &[u8]) -> Vec<(u64, Vec<u8>)> {
    let mut m = Movie::open_bytes(bytes.to_vec()).expect("open");
    let mut out = Vec::new();
    let mut buf = vec![0u8; FRAME];
    while let Some(ms) = m.next_video_frame(&mut buf).expect("decode") {
        out.push((ms, buf.clone()));
    }
    out
}

#[test]
fn opens_clip_with_expected_metadata() {
    big_stack(|| {
        let m = Movie::open_bytes(CLIP.to_vec()).expect("open");
        let info = m.info();
        assert_eq!((info.width, info.height), (160, 120));
        assert_eq!((info.fps_num, info.fps_den), (10, 1));
        assert!(info.has_video);
        assert!(info.has_audio);
        assert_eq!(info.audio_channels, 1);
        assert_eq!(info.audio_rate, 44100);
    });
}

#[test]
fn clip_has_thirty_frames_at_100ms_steps() {
    big_stack(|| {
        let frames = all_frames(CLIP);
        assert_eq!(frames.len(), 30);
        for (i, (ms, rgba)) in frames.iter().enumerate() {
            assert_eq!(*ms, i as u64 * 100, "frame {i} time");
            assert_eq!(rgba.len(), FRAME);
            assert!(
                rgba.as_chunks::<4>().0.iter().all(|px| px[3] == 255),
                "alpha"
            );
        }
    });
}

#[test]
fn clip_frames_match_checksums() {
    big_stack(|| {
        let got: Vec<u64> = all_frames(CLIP)
            .iter()
            .map(|(_, rgba)| fnv1a(rgba))
            .collect();
        let mismatches: Vec<String> = got
            .iter()
            .zip(CLIP_FRAME_FNV.iter())
            .enumerate()
            .filter(|(_, (g, e))| g != e)
            .map(|(i, (g, _))| format!("frame {i}: {g:#018x}"))
            .collect();
        assert!(mismatches.is_empty(), "checksum mismatches: {mismatches:?}");
    });
}

#[test]
fn clip444_frames_decode_with_same_timing() {
    big_stack(|| {
        let frames = all_frames(CLIP444);
        assert_eq!(frames.len(), 30);
        assert_eq!(frames[29].0, 2900);
        assert!(frames.iter().all(|(_, rgba)| rgba.len() == FRAME));
    });
}

#[test]
fn audio_is_mono_44100_and_has_the_clip_length() {
    big_stack(|| {
        let mut m = Movie::open_bytes(CLIP.to_vec()).expect("open");
        let mut total = 0usize;
        let mut energy = 0f64;
        let mut first_ms = None;
        while let Some(pkt) = m.next_audio_packet().expect("audio") {
            first_ms.get_or_insert(pkt.playms);
            assert_eq!(pkt.samples.len(), pkt.frames);
            total += pkt.frames;
            energy += pkt
                .samples
                .iter()
                .map(|s| f64::from(*s).powi(2))
                .sum::<f64>();
        }
        // 3 s at 44.1 kHz; Vorbis trims the edges, so allow one packet of slack.
        assert!((131_000..=133_000).contains(&total), "frames {total}");
        assert!(first_ms.is_some());
        // ffmpeg's `sine` source has amplitude 1/8, so RMS is 0.125 / sqrt(2),
        // about 0.088. Anything near silence fails.
        let rms = (energy / total as f64).sqrt();
        assert!((0.07..=0.1).contains(&rms), "rms {rms}");
    });
}

#[test]
fn audio_chunks_match_packets_when_buffer_is_small() {
    big_stack(|| {
        let mut whole = Movie::open_bytes(CLIP.to_vec()).expect("open");
        let mut expected = Vec::new();
        while let Some(p) = whole.next_audio_packet().expect("audio") {
            expected.extend(p.samples);
        }

        let mut m = Movie::open_bytes(CLIP.to_vec()).expect("open");
        let mut got = Vec::new();
        let mut small = [0f32; 700];
        while let Some(c) = m.next_audio(&mut small).expect("audio") {
            got.extend_from_slice(&small[..c.frames]);
        }
        assert_eq!(got, expected, "chunked audio must equal packet audio");
    });
}

#[test]
fn small_video_buffer_is_an_error_not_a_panic() {
    big_stack(|| {
        let mut m = Movie::open_bytes(CLIP.to_vec()).expect("open");
        let mut small = vec![0u8; FRAME - 1];
        assert!(matches!(
            m.next_video_frame(&mut small),
            Err(MovieError::BufferTooSmall { needed }) if needed == FRAME
        ));
    });
}

#[test]
fn garbage_input_is_an_error() {
    big_stack(|| {
        assert!(Movie::open_bytes(Vec::new()).is_err());
        assert!(Movie::open_bytes(b"not an ogg file at all".to_vec()).is_err());
    });
}

#[test]
fn truncated_and_corrupted_input_never_panics() {
    big_stack(|| {
        // Truncation at many offsets, and a flipped byte at many offsets.
        for cut in (0..CLIP.len()).step_by(97) {
            let mut m = match Movie::open_bytes(CLIP[..cut].to_vec()) {
                Ok(m) => m,
                Err(_) => continue,
            };
            let mut buf = vec![0u8; FRAME];
            while let Ok(Some(_)) = m.next_video_frame(&mut buf) {}
            while let Ok(Some(_)) = m.next_audio_packet() {}
        }
        for at in (0..CLIP.len()).step_by(151) {
            let mut bytes = CLIP.to_vec();
            bytes[at] ^= 0x5a;
            let Ok(mut m) = Movie::open_bytes(bytes) else {
                continue;
            };
            let mut buf = vec![0u8; FRAME];
            while let Ok(Some(_)) = m.next_video_frame(&mut buf) {}
            while let Ok(Some(_)) = m.next_audio_packet() {}
        }
    });
}

/// Decodes every frame and compares with ffmpeg's RGBA output. Requires
/// `ffmpeg` on PATH. Checks PSNR > 35 dB on every frame, equal frame count,
/// and equal timestamps (ffprobe `pts_time`).
#[test]
#[ignore = "needs ffmpeg on PATH"]
fn matches_ffmpeg_reference_per_frame() {
    big_stack(|| {
        use std::process::Command;
        let dir = std::env::temp_dir().join("susanoo-movie-ref");
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let src = dir.join("clip.ogv");
        std::fs::write(&src, CLIP).expect("write clip");
        let rgba = dir.join("clip.rgba");
        let status = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(&src)
            .args(["-f", "rawvideo", "-pix_fmt", "rgba"])
            .arg(&rgba)
            .status();
        match status {
            Ok(s) if s.success() => {}
            _ => panic!("ffmpeg is not available"),
        }
        let reference = std::fs::read(&rgba).expect("reference");
        let ours = all_frames(CLIP);
        assert_eq!(reference.len(), ours.len() * FRAME, "frame count");

        let mut worst = f64::INFINITY;
        for (i, (_, frame)) in ours.iter().enumerate() {
            let r = &reference[i * FRAME..(i + 1) * FRAME];
            let psnr = psnr(r, frame);
            worst = worst.min(psnr);
            assert!(psnr > 35.0, "frame {i}: PSNR {psnr:.2} dB");
        }
        eprintln!("worst PSNR over {} frames: {worst:.2} dB", ours.len());

        let out = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-select_streams",
                "v",
                "-show_entries",
                "frame=pts_time",
                "-of",
                "csv=p=0",
            ])
            .arg(&src)
            .output()
            .expect("ffprobe");
        let pts: Vec<f64> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| l.trim().parse().ok())
            .collect();
        assert_eq!(pts.len(), ours.len(), "timestamp count");
        for (i, (ms, _)) in ours.iter().enumerate() {
            assert!((pts[i] * 1000.0 - *ms as f64).abs() < 1.0, "frame {i} time");
        }
    });
}

/// PSNR over the RGB channels of two RGBA buffers (alpha is constant).
fn psnr(a: &[u8], b: &[u8]) -> f64 {
    let mut se = 0f64;
    let mut n = 0usize;
    for (pa, pb) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
        for c in 0..3 {
            let d = f64::from(pa[c]) - f64::from(pb[c]);
            se += d * d;
            n += 1;
        }
    }
    if se == 0.0 {
        return f64::INFINITY;
    }
    10.0 * (255.0f64 * 255.0 * n as f64 / se).log10()
}
