//! The engine's file system policy, exercised as `filesystem.cpp` asks it:
//! which files a name can mean, in the order they are tried, and which files
//! the font folder scan takes.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::cell::Cell;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use susanoo_core::pathcache;
use susanoo_core::vfs::{Vfs, VfsError};

use crate::files::{Cache, Named, font_files, load_candidates, search};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("susanoo-files-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// The cache the engine's `list` builds: the folder walked as the host lists
/// it, and the search path for what the folder does not cover.
fn cache_of(root: &Path, vfs: Option<&Vfs>) -> Cache {
    let entries = pathcache::walk(root).unwrap();
    Cache::build(&entries, vfs)
}

/// One folder, mounted at the root of the search path.
fn mounted(root: &Path) -> Vfs {
    let mut vfs = Vfs::new();
    vfs.mount(root.to_str().unwrap(), "").unwrap();
    vfs
}

/// The candidates as (path, extension) pairs, for readable assertions.
fn pairs(cache: &Cache, name: &str) -> Vec<(String, String)> {
    let flat = cache.candidates(name.as_bytes());
    assert_eq!(flat.len() % 2, 0, "candidates are pairs");
    flat.chunks(2)
        .map(|pair| {
            (
                String::from_utf8_lossy(&pair[0]).into_owned(),
                String::from_utf8_lossy(&pair[1]).into_owned(),
            )
        })
        .collect()
}

fn pair(path: &str, ext: &str) -> (String, String) {
    (path.to_string(), ext.to_string())
}

#[test]
fn a_name_finds_every_file_it_can_mean() {
    let game = temp_dir("mean");
    write(&game.join("Graphics/Pictures/x.png"), b"png");
    write(&game.join("Graphics/Pictures/x.jpg"), b"jpg");
    write(&game.join("Graphics/Pictures/xyz.png"), b"other");
    let cache = cache_of(&game, None);

    // Both files the name can mean, in the folder's listing order; "xyz.png"
    // continues with 'y', which is neither '.' nor the end, so it is not one.
    assert_eq!(
        pairs(&cache, "Graphics/Pictures/x"),
        vec![
            pair("Graphics/Pictures/x.jpg", "jpg"),
            pair("Graphics/Pictures/x.png", "png"),
        ]
    );

    // Matching ignores case, as games that take Windows for granted expect.
    assert_eq!(
        pairs(&cache, "graphics/pictures/X"),
        pairs(&cache, "Graphics/Pictures/x")
    );

    // A name that spells out its extension matches itself only.
    assert_eq!(
        pairs(&cache, "Graphics/Pictures/xyz.png"),
        vec![pair("Graphics/Pictures/xyz.png", "png")]
    );

    fs::remove_dir_all(&game).unwrap();
}

#[test]
fn a_name_finds_an_extensionless_file() {
    let game = temp_dir("noext");
    write(&game.join("Data/x"), b"no extension");
    write(&game.join("Data/x2"), b"another");
    let cache = cache_of(&game, None);

    assert_eq!(
        pairs(&cache, "Data/x"),
        vec![pair("Data/x", "")],
        "x2 continues with a byte that is not a dot"
    );

    fs::remove_dir_all(&game).unwrap();
}

#[test]
fn a_name_in_a_subfolder_matches_only_there() {
    let game = temp_dir("subfolder");
    write(&game.join("Data/Map001.rxdata"), b"root map");
    write(&game.join("Data/Sub/Map001.rxdata"), b"nested map");
    let cache = cache_of(&game, None);

    assert_eq!(
        pairs(&cache, "Data/Map001"),
        vec![pair("Data/Map001.rxdata", "rxdata")]
    );
    assert_eq!(
        pairs(&cache, "Data/Sub/Map001"),
        vec![pair("Data/Sub/Map001.rxdata", "rxdata")]
    );
    assert_eq!(
        pairs(&cache, "data/sub/map001"),
        vec![pair("Data/Sub/Map001.rxdata", "rxdata")],
        "the folder part ignores case as well"
    );
    assert_eq!(
        pairs(&cache, "Map001"),
        Vec::new(),
        "the root has no such file"
    );

    fs::remove_dir_all(&game).unwrap();
}

#[test]
fn a_name_with_no_match_finds_nothing() {
    let game = temp_dir("nomatch");
    write(&game.join("Audio/BGM/song.ogg"), b"ogg");
    let cache = cache_of(&game, None);

    assert_eq!(pairs(&cache, "Audio/BGM/missing"), Vec::new());
    assert_eq!(
        pairs(&cache, "Audio/SE/song"),
        Vec::new(),
        "another folder is another list"
    );
    assert_eq!(
        pairs(&cache, "Audio/BGM"),
        Vec::new(),
        "a folder is not a file"
    );

    fs::remove_dir_all(&game).unwrap();
}

#[test]
fn an_empty_folder_has_no_candidates() {
    let game = temp_dir("empty");
    fs::create_dir_all(game.join("Graphics/Pictures")).unwrap();
    write(&game.join("Game.ini"), b"[Game]");
    let cache = cache_of(&game, None);

    assert_eq!(pairs(&cache, "Graphics/Pictures/x"), Vec::new());
    assert_eq!(
        pairs(&cache, "Graphics/Pictures"),
        Vec::new(),
        "the listing names the folder, not a file in it"
    );

    fs::remove_dir_all(&game).unwrap();
}

#[test]
fn candidates_come_in_the_listing_order() {
    let game = temp_dir("order");
    write(&game.join("Audio/BGM/x.OGG"), b"ogg");
    write(&game.join("Audio/BGM/x.mid"), b"mid");
    let cache = cache_of(&game, None);

    // The engine's path cache listed mixed-case names in byte order, so "OGG"
    // ('O' = 0x4f) came before "mid" ('m' = 0x6d); sorting the lower-case
    // names instead would try "x.mid" first. The extension handed on is the
    // lower-case one in both cases.
    assert_eq!(
        pairs(&cache, "Audio/BGM/x"),
        vec![
            pair("Audio/BGM/x.OGG", "ogg"),
            pair("Audio/BGM/x.mid", "mid"),
        ]
    );

    fs::remove_dir_all(&game).unwrap();
}

#[test]
fn the_search_path_outside_the_game_folder_is_searched_too() {
    let game = temp_dir("game");
    write(&game.join("Data/Map001.rxdata"), b"map");
    let rtp = temp_dir("rtp");
    write(&rtp.join("Audio/BGM/song.ogg"), b"ogg");

    let mut vfs = mounted(&game);
    vfs.mount(rtp.to_str().unwrap(), "RTP").unwrap();
    let cache = cache_of(&game, Some(&vfs));

    // The patch and RTP folders are not in the game folder's listing, so the
    // search path is enumerated as well, as the engine enumerated it.
    assert_eq!(
        pairs(&cache, "RTP/Audio/BGM/song"),
        vec![pair("RTP/Audio/BGM/song.ogg", "ogg")]
    );
    assert_eq!(
        pairs(&cache, "Data/Map001"),
        vec![pair("Data/Map001.rxdata", "rxdata")],
        "the listing's own names are not duplicated by the walk"
    );

    fs::remove_dir_all(&game).unwrap();
    fs::remove_dir_all(&rtp).unwrap();
}

#[test]
fn the_font_scan_takes_ttf_and_otf_from_a_fonts_folder() {
    let game = temp_dir("fonts");
    write(&game.join("Fonts/arial.ttf"), b"font");
    write(&game.join("Fonts/Times.OTF"), b"font");
    write(&game.join("Fonts/readme.txt"), b"not a font");
    write(&game.join("Fonts/sub/nested.ttf"), b"font in a subfolder");
    write(&game.join("fonts/lower.ttf"), b"font");
    write(&game.join("Pictures/pic.ttf"), b"not in Fonts");

    let vfs = mounted(&game);
    assert_eq!(
        font_files(&vfs),
        vec![
            b"Fonts/Times.OTF".to_vec(),
            b"Fonts/arial.ttf".to_vec(),
            b"fonts/lower.ttf".to_vec(),
        ],
        "both folders match by case, only the folder's own files count"
    );

    fs::remove_dir_all(&game).unwrap();
}

#[test]
fn a_game_without_a_fonts_folder_has_no_font_files() {
    let game = temp_dir("nofonts");
    write(&game.join("Graphics/pic.png"), b"png");
    let vfs = mounted(&game);

    assert_eq!(font_files(&vfs), Vec::<Vec<u8>>::new());

    fs::remove_dir_all(&game).unwrap();
}

/// The bytes of one candidate, read the way `files::read_candidate` reads one
/// (`None` when it is not on the search path).
fn read_from(vfs: &Vfs, path: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let path = std::str::from_utf8(path).unwrap();
    match vfs.open(path) {
        Ok(mut file) => {
            let mut data = Vec::new();
            file.read_to_end(&mut data).unwrap();
            Ok(Some(data))
        }
        Err(VfsError::NotFound) => Ok(None),
        Err(err) => Err(format!("{err:?}")),
    }
}

/// `files::load_named` over a local folder: the name's candidates from the
/// cache, read from the search path, then the same search `load_candidates` runs.
fn load_from<T>(
    cache: &Cache,
    vfs: &Vfs,
    name: &str,
    load: impl FnMut(&[u8]) -> Result<T, String>,
) -> Result<Named<T>, String> {
    let candidates = cache.candidates(name.as_bytes());
    load_candidates(&candidates, |path| read_from(vfs, path), load)
}

fn loaded(answer: Result<Named<Vec<u8>>, String>) -> Vec<u8> {
    match answer {
        Ok(Named::Found(bytes)) => bytes,
        Ok(_) => panic!("the name did not load"),
        Err(err) => panic!("the name failed: {err}"),
    }
}

#[test]
fn a_picture_loads_by_its_name_without_the_extension() {
    let game = temp_dir("noext");
    write(&game.join("Graphics/Pictures/rgba.png"), b"png bytes");
    let vfs = mounted(&game);
    let cache = cache_of(&game, None);

    let bytes = loaded(load_from(&cache, &vfs, "Graphics/Pictures/rgba", |b| {
        Ok(b.to_vec())
    }));
    assert_eq!(bytes, b"png bytes");

    fs::remove_dir_all(&game).unwrap();
}

#[test]
fn a_picture_loads_whatever_the_case_of_its_name() {
    let game = temp_dir("case");
    write(&game.join("Graphics/Pictures/packed.png"), b"packed bytes");
    let vfs = mounted(&game);
    let cache = cache_of(&game, None);

    let bytes = loaded(load_from(&cache, &vfs, "graphics/PICTURES/Packed", |b| {
        Ok(b.to_vec())
    }));
    assert_eq!(bytes, b"packed bytes");

    fs::remove_dir_all(&game).unwrap();
}

#[test]
fn a_name_no_file_can_mean_is_no_file() {
    let game = temp_dir("missing");
    write(&game.join("Graphics/Pictures/rgba.png"), b"png bytes");
    let vfs = mounted(&game);
    let cache = cache_of(&game, None);

    let answer = load_from(&cache, &vfs, "Graphics/Pictures/does_not_exist", |b| {
        Ok(b.to_vec())
    });
    assert!(
        matches!(answer, Ok(Named::NoFile)),
        "a missing picture is ENOENT"
    );

    fs::remove_dir_all(&game).unwrap();
}

#[test]
fn an_empty_file_is_found_but_not_readable() {
    let game = temp_dir("empty");
    write(&game.join("Graphics/Pictures/blank.png"), b"");
    let vfs = mounted(&game);
    let cache = cache_of(&game, None);

    let answer = load_from(&cache, &vfs, "Graphics/Pictures/blank", |b| Ok(b.to_vec()));
    assert!(
        matches!(answer, Ok(Named::Unreadable)),
        "found, but not an image"
    );

    fs::remove_dir_all(&game).unwrap();
}

#[test]
fn a_decoder_error_stops_at_the_first_file_found() {
    let game = temp_dir("broken");
    write(&game.join("Graphics/Pictures/damaged.png"), b"not a png");
    write(&game.join("Graphics/Pictures/damaged.jpg"), b"not a jpg");
    let vfs = mounted(&game);
    let cache = cache_of(&game, None);

    // Both files are candidates; the first one that opens is the answer, and
    // its decoder's error is the answer too: the engine's handler threw there.
    let tried = Cell::new(0);
    let answer = load_from(&cache, &vfs, "Graphics/Pictures/damaged", |_| {
        tried.set(tried.get() + 1);
        Err::<Vec<u8>, _>("decoder: bad header".to_string())
    });
    assert_eq!(answer.err().as_deref(), Some("decoder: bad header"));
    assert_eq!(
        tried.get(),
        1,
        "a decoder error is not passed on to the next file"
    );

    fs::remove_dir_all(&game).unwrap();
}

#[test]
fn a_file_made_after_the_listing_is_found_by_its_name() {
    let game = temp_dir("late");
    write(&game.join("Graphics/Pictures/rgba.png"), b"listed");
    let vfs = mounted(&game);
    let cache = cache_of(&game, None);
    // A screenshot or `to_file`: the folder was listed before it existed.
    write(&game.join("Graphics/Pictures/late.png"), b"made later");
    let name = "Graphics/Pictures/late.png";

    let answer = search(
        Some(cache.candidates(name.as_bytes())),
        name,
        |path| read_from(&vfs, path),
        |bytes| Ok(bytes.to_vec()),
    );
    assert!(matches!(answer, Ok(Named::Found(ref bytes)) if bytes == b"made later"));

    // Without a path cache the name is all there is.
    let answer = search(
        None,
        "Graphics/Pictures/rgba.png",
        |path| read_from(&vfs, path),
        |bytes| Ok(bytes.to_vec()),
    );
    assert!(matches!(answer, Ok(Named::Found(ref bytes)) if bytes == b"listed"));

    // A folder is not a picture, and what does not open is no file.
    let folder = "Graphics/Pictures";
    let answer = search(
        Some(cache.candidates(folder.as_bytes())),
        folder,
        |path| read_from(&vfs, path),
        |bytes| Ok(bytes.to_vec()),
    );
    assert!(matches!(answer, Ok(Named::NoFile)));

    fs::remove_dir_all(&game).unwrap();
}
