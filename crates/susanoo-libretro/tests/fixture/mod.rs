//! The test game the core's tests run: a real RGSS1 folder made from source.
//!
//! `Data/Scripts.rxdata` is `Marshal.dump([[1, "Main", Zlib::Deflate.deflate(code)]])`,
//! byte for byte what RPG Maker writes (a Marshal 4.8 array of a fixnum, an
//! UTF-8 string and a binary string), so the engine's own runner reads it. The
//! audio is a short stereo WAV tone. Both test binaries include this module;
//! what one does not use is the other's, not dead code.
#![allow(dead_code)]

use std::ffi::CString;
use std::io::Write;
use std::path::PathBuf;

/* ---- the test game ------------------------------------------------------- */

/// Marshal's length encoding (`w_long`): `len + 5` for 0..=122, otherwise a
/// count of the significant bytes and those bytes, little-endian.
pub fn marshal_length(out: &mut Vec<u8>, len: usize) {
    if len < 123 {
        out.push(len as u8 + 5);
        return;
    }
    let bytes = (len as u32).to_le_bytes();
    let significant = bytes
        .iter()
        .rposition(|byte| *byte != 0)
        .map_or(1, |index| index + 1);
    out.push(significant as u8);
    out.extend_from_slice(&bytes[..significant]);
}

/// `Data/Scripts.rxdata`: `Marshal.dump([[1, "Main", Zlib::Deflate.deflate(code)]])`,
/// byte for byte what RPG Maker writes (a Marshal 4.8 array of a fixnum, an
/// UTF-8 string and a binary string).
pub fn scripts_rxdata(code: &str) -> Vec<u8> {
    let mut deflated = Vec::new();
    let mut encoder =
        flate2::write::ZlibEncoder::new(&mut deflated, flate2::Compression::default());
    encoder.write_all(code.as_bytes()).unwrap();
    encoder.finish().unwrap();

    let name = b"Main";
    let mut out = vec![
        0x04, 0x08, // Marshal 4.8
        0x5b, 0x06, // array of 1
        0x5b, 0x08, // array of 3
        0x69, 0x06, // 1, the section's id
        0x49, // a string with instance variables
        0x22, // a string
    ];
    marshal_length(&mut out, name.len());
    out.extend_from_slice(name);
    out.extend_from_slice(&[0x06, 0x3a, 0x06, 0x45, 0x54]); // 1 ivar, :E => true (UTF-8)
    out.push(0x22);
    marshal_length(&mut out, deflated.len());
    out.extend_from_slice(&deflated);
    out
}

/// A short stereo 16-bit WAV: a 440 Hz tone, so the mix has something to play.
pub fn tone_wav() -> Vec<u8> {
    let rate = 44_100u32;
    let frames = rate / 2;
    let mut pcm = Vec::with_capacity(frames as usize * 4);
    for frame in 0..frames {
        let value = (f64::sin(std::f64::consts::TAU * 440.0 * f64::from(frame) / f64::from(rate))
            * 12_000.0) as i16;
        pcm.extend_from_slice(&value.to_le_bytes());
        pcm.extend_from_slice(&value.to_le_bytes());
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&2u16.to_le_bytes()); // stereo
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 4).to_le_bytes()); // byte rate
    out.extend_from_slice(&4u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(&pcm);
    out
}

/// The game's script: a blue screen, music, a save in `System.data_directory`
/// and a loop of frames that stops once the pad pressed Enter (`Input::C`).
pub const LIFECYCLE_SCRIPT: &str = r#"
bitmap = Bitmap.new(640, 480)
bitmap.fill_rect(0, 0, 640, 480, Color.new(0, 128, 255))
sprite = Sprite.new
sprite.bitmap = bitmap
begin
  Audio.bgm_play("Audio/BGM/tone", 100, 100)
rescue Exception
end
dir = System.data_directory
status = lambda do |n, c, k|
  File.open(File.join(dir, "libretro-status.txt"), "wb") { |f| f.write("frames=#{n} c=#{c} keys=#{k}") }
end
# Infinite Fusion's `PokemonLoadScreen#copyKeybindings`, the same two lines: a
# bare name concatenated onto `System.data_directory`, so that value has to end
# with the separator. Without it the destination is a file beside the directory
# (`/savekeybindings.mkxp1`) and opening it is `No such file or directory @
# rb_sysopen` — the failure a real game reported on a phone.
keys = "absent"
begin
  source = "Data/keybindings.mkxp1"
  destination = System.data_directory + 'keybindings.mkxp1'
  payload = File.binread(source)
  File.open(destination, "wb") { |f| f.write(payload) }
  keys = (File.file?(destination) && File.binread(destination) == payload) ? "present" : "broken"
  # The other half of the same contract: a game that writes `dir + '/name'`
  # (a doubled separator now) must still reach the same file in the directory.
  joined = System.data_directory + '/keybindings.mkxp1'
  keys = "separator-doubled" unless keys == "present" && File.binread(joined) == payload
rescue Exception => error
  keys = "raised #{error.class}: #{error.message}"
end
status.call(0, false, keys)
n = 0
seen = false
while n < 120
  Graphics.update
  Input.update
  n += 1
  seen = true if Input.press?(Input::C)
  status.call(n, seen, keys)
  break if n >= 6 && seen
end
Graphics.update
status.call(n, seen, keys)
exit
"#;

pub struct Game {
    pub root: PathBuf,
    pub game: PathBuf,
    pub save: PathBuf,
    pub system: PathBuf,
    pub ini: CString,
}

impl Game {
    /// The game, made in a fresh temporary folder. `script` is its RGSS1 entry
    /// point.
    pub fn build(name: &str, script: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "susanoo-libretro-fixture-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let game = root.join("game");
        let save = root.join("save");
        let system = root.join("system");
        std::fs::create_dir_all(game.join("Data")).unwrap();
        std::fs::create_dir_all(game.join("Audio/BGM")).unwrap();
        std::fs::create_dir_all(&save).unwrap();
        std::fs::create_dir_all(&system).unwrap();
        std::fs::write(
            game.join("Game.ini"),
            b"[Game]\nLibrary=RGSS104E.dll\nScripts=Data\\Scripts.rxdata\nTitle=Libretro Test\nRTP1=\n",
        )
        .unwrap();
        std::fs::write(game.join("Data/Scripts.rxdata"), scripts_rxdata(script)).unwrap();
        std::fs::write(game.join("Audio/BGM/tone.wav"), tone_wav()).unwrap();
        // The file a game copies *into* its data directory by appending a bare
        // name to it (Infinite Fusion's keybindings).
        std::fs::write(
            game.join("Data/keybindings.mkxp1"),
            b"libretro-keybindings\n",
        )
        .unwrap();
        let ini = CString::new(game.join("Game.ini").to_string_lossy().as_ref()).unwrap();
        Self {
            root,
            game,
            save,
            system,
            ini,
        }
    }

    /// Every file of the game's folder, so a write into it can be seen.
    pub fn files(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut stack = vec![self.game.clone()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    out.push(path.strip_prefix(&self.game).unwrap().to_path_buf());
                }
            }
        }
        out.sort();
        out
    }
}

impl Drop for Game {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The status the test games write into the save directory.
pub fn status(game: &Game) -> String {
    std::fs::read_to_string(game.save.join("libretro-status.txt")).unwrap_or_default()
}
