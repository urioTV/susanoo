//! Tests for `config_host.rs`: the option table, the argument reading, the
//! INI reader and the resolution against a fake file system. The resolution
//! goes through the JSON store (json_host.rs), so every test releases what it
//! takes.

use std::collections::HashMap;
use std::ffi::CStr;

use super::*;

/// The engine built with xBRZ: the option is in the defaults.
const WITH_XBRZ: u32 = FEATURE_EXTRA_SHADERS;
const NO_FEATURES: u32 = 0;

/// A file system made of a map, with the calls recorded.
#[derive(Default)]
struct Fake {
    files: HashMap<String, Vec<u8>>,
    vars: HashMap<String, String>,
    enter_ok: bool,
    entered: Vec<String>,
}

impl Fake {
    fn new() -> Self {
        Self {
            enter_ok: true,
            ..Self::default()
        }
    }

    fn file(mut self, path: &str, text: &str) -> Self {
        self.files
            .insert(path.to_string(), text.as_bytes().to_vec());
        self
    }

    fn var(mut self, name: &str, value: &str) -> Self {
        self.vars.insert(name.to_string(), value.to_string());
        self
    }
}

impl Env for Fake {
    fn file_exists(&self, path: &str) -> bool {
        self.files.contains_key(path)
    }

    fn read_file(&self, path: &str) -> Option<Bytes> {
        self.files.get(path).cloned()
    }

    fn enter_dir(&mut self, path: &str) -> bool {
        self.entered.push(path.to_string());
        self.enter_ok
    }

    /// Lexical cleanup as the host does it, without the working directory:
    /// '\\' becomes '/', and '//' and '/./' collapse.
    fn normalize(&self, path: &str, _absolute: bool) -> String {
        let mut out = path.replace('\\', "/");
        while out.contains("//") || out.contains("/./") {
            out = out.replace("//", "/").replace("/./", "/");
        }
        out
    }

    /// The preference folder of the app, whatever the organisation.
    fn pref_path(&self, _org: &str, app: &str) -> String {
        format!("/pref/{app}/")
    }

    fn var(&self, name: &str) -> Option<String> {
        self.vars.get(name).cloned()
    }
}

/// The raw JSON of a resolution as the engine hands it to Ruby.
fn raw_text(root: u64) -> String {
    if root == 0 {
        return "null".to_string();
    }
    // SAFETY: the table is the host's; the string is freed through it.
    unsafe {
        let text = (HOST_JSON.stringify)(HOST_JSON.user, root, 0);
        let out = CStr::from_ptr(text).to_string_lossy().into_owned();
        (HOST_JSON.free_string)(HOST_JSON.user, text);
        out
    }
}

fn argv(list: &[&str]) -> Vec<Bytes> {
    list.iter().map(|arg| arg.as_bytes().to_vec()).collect()
}

/// One resolution: its settings, its messages and its raw JSON.
struct Run {
    settings: Settings,
    messages: Vec<String>,
    raw: String,
}

fn run_with(fake: &mut Fake, args: &[&str], features: u32) -> Run {
    let (settings, messages, root) = resolve_with(fake, &argv(args), features);
    let raw = raw_text(root);
    store::release(root);
    Run {
        settings,
        messages,
        raw,
    }
}

fn go(fake: &mut Fake, args: &[&str]) -> Run {
    run_with(fake, args, WITH_XBRZ)
}

fn text(bytes: &str) -> Bytes {
    bytes.as_bytes().to_vec()
}

// ---------------------------------------------------------------------------
// The option table.

#[test]
fn option_names_are_unique_and_keep_their_case() {
    let mut names: Vec<&str> = OPTIONS.iter().map(|(name, _)| *name).collect();
    let count = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), count, "an option is listed twice");
    // Names the engine and Ruby read verbatim.
    for name in [
        "JITEnable",
        "YJITEnable",
        "SESourceCount",
        "BGMTrackCount",
        "RTP",
        "rubyLoadpath",
    ] {
        assert!(OPTIONS.iter().any(|(n, _)| *n == name), "{name} missing");
    }
}

#[test]
fn defaults_follow_the_table_and_the_xbrz_feature() {
    let mut fake = Fake::new();
    let with = run_with(&mut fake, &["susanoo"], WITH_XBRZ);
    assert!(with.raw.contains("\"xbrzScalingFactor\":1"));
    let without = run_with(&mut fake, &["susanoo"], NO_FEATURES);
    assert!(!without.raw.contains("xbrzScalingFactor"));
    // Read from the same defaults either way.
    assert_eq!(with.settings.rgss_version, without.settings.rgss_version);
}

#[test]
fn default_resolution_with_no_files() {
    let mut fake = Fake::new();
    let run = go(&mut fake, &["susanoo"]);
    let s = &run.settings;
    assert_eq!(s.rgss_version, 1, "no scripts: RGSS 1");
    assert_eq!((s.def_screen_w, s.def_screen_h), (640, 480));
    assert_eq!(s.game_title, text("mkxp-z"));
    assert_eq!(s.window_title, text("mkxp-z"));
    assert_eq!(s.exec_name, text("Game"));
    assert_eq!(s.data_path_org, text("."));
    assert_eq!(s.data_path_app, text("mkxp-z"));
    assert_eq!(s.se_source_count, 6);
    assert_eq!(s.bgm_track_count, 1);
    assert_eq!(s.font_hinting, 3);
    assert!(s.font_kerning && s.enable_reset && s.enable_settings);
    assert!(s.win_resizable && s.fixed_aspect_ratio && s.path_cache);
    assert!(s.allow_symlinks && !s.fullscreen && !s.vsync);
    assert_eq!(s.xbrz_scaling_factor, 1.0);
    assert_eq!(
        s.binding_names,
        [
            text("A"),
            text("B"),
            text("C"),
            text("X"),
            text("Y"),
            text("Z"),
            text("L"),
            text("R")
        ]
    );
    assert!(s.solid_fonts.is_empty() && s.rtps.is_empty());
    assert!(s.launch_args.is_empty() && !s.editor_debug && !s.editor_battle_test);
    assert!(!s.game_folder_failed);
    assert_eq!(s.custom_data_path, text("/pref/mkxp-z/"));
    assert_eq!(s.user_conf_path, text("/pref/mkxp-z/mkxp.json"));
    // The raw JSON is the merged options, with the defaults in it.
    assert!(run.raw.contains("\"rgssVersion\":0"));
    assert!(run.raw.contains("\"bindingNames\""));
    assert_eq!(run.messages, vec!["Could not read Game.ini".to_string()]);
}

#[test]
fn xbrz_option_is_read_as_an_integer() {
    let mut fake = Fake::new().file("mkxp.json", "{xbrzScalingFactor: 3.7}");
    let run = go(&mut fake, &["susanoo"]);
    assert_eq!(run.settings.xbrz_scaling_factor, 3.0);
}

// ---------------------------------------------------------------------------
// Arguments.

#[test]
fn arguments_read_the_editor_flags_and_the_file_flags() {
    let parsed = Arguments::parse(&argv(&[
        "susanoo",
        "debug",
        "--mkxpz-game-folder=/g",
        "x",
        "--mkxpz-config=/h.json",
        "--mkxpz-game-folder=/last",
        "debug",
    ]));
    assert!(parsed.editor_debug && !parsed.editor_battle_test);
    assert_eq!(parsed.game_folder, Some(text("/last")));
    assert_eq!(parsed.host_conf, text("/h.json"));
    assert_eq!(parsed.launch_args, vec![text("x")]);
}

#[test]
fn test_and_btest_are_passed_on_except_btest_is_an_editor_flag() {
    let test = Arguments::parse(&argv(&["susanoo", "test"]));
    assert!(test.editor_debug);
    assert_eq!(test.launch_args, vec![text("test")]);
    let btest = Arguments::parse(&argv(&["susanoo", "btest", "a"]));
    assert!(btest.editor_battle_test && !btest.editor_debug);
    assert_eq!(btest.launch_args, vec![text("btest"), text("a")]);
}

#[test]
fn a_bare_program_name_has_no_arguments() {
    assert_eq!(Arguments::parse(&argv(&["susanoo"])), Arguments::default());
    assert_eq!(Arguments::parse(&[]), Arguments::default());
}

#[test]
fn an_empty_game_folder_flag_counts_as_none() {
    let mut fake = Fake::new();
    let run = go(&mut fake, &["susanoo", "--mkxpz-game-folder="]);
    assert!(run.settings.game_folder.is_empty());
    assert!(fake.entered.is_empty());
}

// ---------------------------------------------------------------------------
// Game.ini.

#[test]
fn ini_sections_and_names_ignore_case_and_values_are_trimmed() {
    let ini = Ini::parse(b"[GAME]\ntitle =  Hello World \nScripts=Data\\S.rxdata\n");
    assert_eq!(ini.get("game", "TITLE"), text("Hello World"));
    assert_eq!(ini.get("Game", "Scripts"), text("Data\\S.rxdata"));
    assert_eq!(ini.get("Game", "Missing"), Bytes::new());
    assert_eq!(ini.get("Other", "Title"), Bytes::new());
}

#[test]
fn ini_handles_crlf_comments_short_lines_and_repeated_keys() {
    let ini = Ini::parse(
        b"# note\r\n[Game]\r\nTitle=First\r\nTitle=Second\r\n#Scripts=No\r\nScripts=S=1\r\n",
    );
    assert_eq!(
        ini.get("Game", "Title"),
        text("Second"),
        "a later key replaces"
    );
    assert_eq!(
        ini.get("Game", "Scripts"),
        text("S=1"),
        "the value keeps later '='"
    );
    assert_eq!(
        ini.get("Game", "#Scripts"),
        Bytes::new(),
        "a comment line is not a key"
    );
}

#[test]
fn ini_drops_a_last_line_without_a_newline_as_the_engine_did() {
    // std::getline reports end of file on that line, and the engine's loop
    // stopped there. The title below is therefore not read.
    let ini = Ini::parse(b"[Game]\nTitle=Lost");
    assert_eq!(ini.get("Game", "Title"), Bytes::new());
    let ini = Ini::parse(b"[Game]\nTitle=Kept\nScripts=Data/Scripts.rvdata2\n");
    assert_eq!(ini.get("Game", "Title"), text("Kept"));
}

#[test]
fn ini_properties_before_a_section_go_to_the_unnamed_section() {
    let ini = Ini::parse(b"Title=Loose\n[Game]\nTitle=Named\n");
    assert_eq!(ini.get("", "Title"), text("Loose"));
    assert_eq!(ini.get("Game", "Title"), text("Named"));
}

#[test]
fn ini_of_an_empty_file_is_empty() {
    assert_eq!(Ini::parse(b""), Ini::default());
    assert_eq!(Ini::parse(b"\n\n"), Ini::default());
}

#[test]
fn rgss_version_follows_the_scripts_extension() {
    assert_eq!(rgss_from_scripts(b"Data/Scripts.rvdata2"), 3);
    assert_eq!(rgss_from_scripts(b"Data/Scripts.rvdata"), 2);
    assert_eq!(rgss_from_scripts(b"Data/Scripts.rxdata"), 1);
    assert_eq!(
        rgss_from_scripts(b"Data/Scripts.RVDATA2"),
        1,
        "the match is case sensitive"
    );
    assert_eq!(
        rgss_from_scripts(b".rvdata"),
        2,
        "the first byte is never a separator"
    );
    assert_eq!(rgss_from_scripts(b""), 1);
    assert_eq!(rgss_from_scripts(b"noext"), 1);
}

#[test]
fn screen_sizes_default_by_rgss_version() {
    assert_eq!(screen_size(1, 0, 0), (640, 480));
    assert_eq!(screen_size(2, 0, 0), (544, 416));
    assert_eq!(screen_size(3, -5, 0), (544, 416));
    assert_eq!(screen_size(1, 800, 0), (800, 480));
    assert_eq!(screen_size(3, 320, 240), (320, 240));
}

#[test]
fn game_ini_sets_title_scripts_and_the_guessed_version() {
    let mut fake = Fake::new().file(
        "Game.ini",
        "[Game]\r\nTitle=My Game\r\nScripts=Data\\Scripts.rvdata2\r\nRTP=x\r\nLibrary=y\r\nX=1\r\n",
    );
    let run = go(&mut fake, &["susanoo"]);
    let s = &run.settings;
    assert_eq!(s.game_title, text("My Game"));
    assert_eq!(s.game_scripts, text("Data/Scripts.rvdata2"));
    assert_eq!(s.rgss_version, 3);
    assert_eq!((s.def_screen_w, s.def_screen_h), (544, 416));
    assert_eq!(s.window_title, text("My Game"));
    assert_eq!(s.data_path_app, text("My Game"));
    assert!(run.messages.is_empty(), "{:?}", run.messages);
}

#[test]
fn game_ini_missing_title_and_scripts_are_reported() {
    let mut fake = Fake::new().file("Game.ini", "[Game]\nTitle=\r\n");
    let run = go(&mut fake, &["susanoo"]);
    assert_eq!(run.settings.game_title, text("mkxp-z"));
    assert_eq!(
        run.messages,
        vec![
            "Game.ini: Could not find Game.Title".to_string(),
            "Game.ini: Could not find Game.Scripts".to_string(),
        ]
    );
}

#[test]
fn a_missing_game_ini_is_reported_and_the_engine_goes_on() {
    let mut fake = Fake::new();
    let run = go(&mut fake, &["susanoo"]);
    assert_eq!(run.messages, vec!["Could not read Game.ini".to_string()]);
}

#[test]
fn the_exec_name_picks_the_ini_file() {
    let mut fake = Fake::new()
        .file("Game.ini", "[Game]\nTitle=Wrong\n")
        .file("Other.ini", "[Game]\nTitle=Right\n");
    let run = go(&mut fake, &["susanoo"]);
    assert_eq!(run.settings.game_title, text("Wrong"));
    let mut fake = Fake::new()
        .file("Game.ini", "[Game]\nTitle=Wrong\n")
        .file("Other.ini", "[Game]\nTitle=Right\n");
    let run = go(&mut fake, &["susanoo", "--mkxpz-config=/none.json"]);
    assert_eq!(run.settings.game_title, text("Wrong"));
    let mut fake = Fake::new()
        .file("Game.ini", "[Game]\nTitle=Wrong\n")
        .file("Other.ini", "[Game]\nTitle=Right\n")
        .file("mkxp.json", "{execName: \"Other\"}");
    let run = go(&mut fake, &["susanoo"]);
    assert_eq!(run.settings.game_title, text("Right"));
}

#[test]
fn a_zero_rgss_version_from_the_options_is_guessed_from_scripts() {
    let mut fake = Fake::new()
        .file("Game.ini", "[Game]\nTitle=T\nScripts=Scripts.rvdata\n")
        .file("mkxp.json", "{rgssVersion: 0}");
    let run = go(&mut fake, &["susanoo"]);
    assert_eq!(run.settings.rgss_version, 2);
}

#[test]
fn an_explicit_rgss_version_overrides_the_scripts() {
    let mut fake = Fake::new()
        .file("Game.ini", "[Game]\nTitle=T\nScripts=Scripts.rvdata2\n")
        .file("mkxp.json", "{rgssVersion: 1}");
    let run = go(&mut fake, &["susanoo"]);
    assert_eq!(run.settings.rgss_version, 1);
    assert_eq!(
        (run.settings.def_screen_w, run.settings.def_screen_h),
        (640, 480)
    );
}

#[test]
fn a_title_in_utf8_is_kept_as_it_is() {
    let mut fake = Fake::new().file("Game.ini", "[Game]\nTitle=ゲーム\nScripts=Scripts.rxdata\n");
    let run = go(&mut fake, &["susanoo"]);
    assert_eq!(run.settings.game_title, text("ゲーム"));
}

// ---------------------------------------------------------------------------
// The merge: the game's file, the host's, the user's, and the order between.

#[test]
fn the_host_file_wins_over_the_game_and_the_user() {
    let mut fake = Fake::new()
        .file(
            "mkxp.json",
            "{debugMode: false, vsync: false, windowTitle: \"game\"}",
        )
        .file("/host.json", "{vsync: true}")
        .file(
            "/pref/T/mkxp.json",
            "{debugMode: true, vsync: false, windowTitle: \"user\"}",
        )
        .file("Game.ini", "[Game]\nTitle=T\nScripts=Scripts.rxdata\n");
    let run = go(&mut fake, &["susanoo", "--mkxpz-config=/host.json"]);
    assert_eq!(run.settings.user_conf_path, text("/pref/T/mkxp.json"));
    assert!(run.settings.vsync, "the host's file is merged again last");
    assert!(
        run.settings.debug_mode,
        "the user's file overrides the game's"
    );
    assert_eq!(run.settings.window_title, text("user"));
}

#[test]
fn a_susanoo_data_path_names_the_user_file() {
    let mut fake = Fake::new()
        .file("/host.json", "{susanooDataPath: \"/saves\", vsync: true}")
        .file("/saves/mkxp.json", "{fullscreen: true}")
        .file("Game.ini", "[Game]\nTitle=T\nScripts=Scripts.rxdata\n");
    let run = go(&mut fake, &["susanoo", "--mkxpz-config=/host.json"]);
    assert_eq!(run.settings.custom_data_path, text("/saves"));
    assert_eq!(run.settings.user_conf_path, text("/saves/mkxp.json"));
    assert!(run.settings.fullscreen);
}

#[test]
fn the_user_file_cannot_change_what_was_read_before_the_game_folder() {
    let mut fake = Fake::new()
        .file("mkxp.json", "{rgssVersion: 1, pathCache: true}")
        .file(
            "/saves/mkxp.json",
            "{rgssVersion: 3, pathCache: false, execName: \"X\"}",
        )
        .file("/host.json", "{susanooDataPath: \"/saves\"}")
        .file("Game.ini", "[Game]\nTitle=T\nScripts=Scripts.rvdata2\n");
    let run = go(&mut fake, &["susanoo", "--mkxpz-config=/host.json"]);
    assert_eq!(run.settings.rgss_version, 1, "read before the user's file");
    assert!(run.settings.path_cache);
    assert_eq!(run.settings.exec_name, text("Game"));
}

#[test]
fn the_game_folder_flag_wins_over_the_host_file() {
    let mut fake = Fake::new()
        .file("/host.json", "{gameFolder: \"/from/host\"}")
        .file("Game.ini", "[Game]\nTitle=T\nScripts=Scripts.rxdata\n");
    let run = go(
        &mut fake,
        &[
            "susanoo",
            "--mkxpz-config=/host.json",
            "--mkxpz-game-folder=/argv",
        ],
    );
    assert_eq!(run.settings.game_folder, text("/argv"));
    assert_eq!(fake.entered, vec!["/argv".to_string()]);
}

#[test]
fn a_game_folder_that_cannot_be_entered_fails_the_resolution() {
    let mut fake = Fake::new();
    fake.enter_ok = false;
    let run = go(&mut fake, &["susanoo", "--mkxpz-game-folder=/nowhere"]);
    assert!(run.settings.game_folder_failed);
    assert_eq!(run.raw, "null");
}

#[test]
fn the_game_folders_mkxp_json_is_read_before_the_folder_is_entered() {
    let mut fake = Fake::new()
        .file("/game/mkxp.json", "{vsync: true}")
        .file("Game.ini", "[Game]\nTitle=T\nScripts=Scripts.rxdata\n");
    let run = go(&mut fake, &["susanoo", "--mkxpz-game-folder=/game"]);
    assert!(
        run.settings.vsync,
        "the game's own file is in the game folder"
    );
    assert_eq!(fake.entered, vec!["/game".to_string()]);
    assert!(run.messages.is_empty());
}

#[test]
fn with_a_game_folder_the_working_directorys_mkxp_json_is_not_read() {
    let mut fake = Fake::new()
        .file("mkxp.json", "{vsync: true}")
        .file("Game.ini", "[Game]\nTitle=T\nScripts=Scripts.rxdata\n");
    let run = go(&mut fake, &["susanoo", "--mkxpz-game-folder=/game"]);
    assert!(!run.settings.vsync);
}

#[test]
fn the_host_files_game_folder_is_read_when_no_flag_names_one() {
    let mut fake = Fake::new()
        .file("/host.json", "{gameFolder: \"/from/host\"}")
        .file("/from/host/mkxp.json", "{vsync: true}")
        .file("Game.ini", "[Game]\nTitle=T\nScripts=Scripts.rxdata\n");
    let run = go(&mut fake, &["susanoo", "--mkxpz-config=/host.json"]);
    assert!(run.settings.vsync);
    assert_eq!(fake.entered, vec!["/from/host".to_string()]);
}

#[test]
fn a_broken_game_file_is_reported_with_its_name_before_the_folder_is_entered() {
    let mut fake = Fake::new().file("/game/mkxp.json", "{vsync: ");
    fake.enter_ok = false;
    let run = go(&mut fake, &["susanoo", "--mkxpz-game-folder=/game"]);
    assert!(run.settings.game_folder_failed);
    assert_eq!(run.messages.len(), 1);
    assert!(run.messages[0].starts_with("Failed to parse mkxp.json : "));
}

#[test]
fn an_unparsable_file_is_reported_and_ignored() {
    let mut fake = Fake::new()
        .file("mkxp.json", "{vsync: ")
        .file("Game.ini", "[Game]\nTitle=T\nScripts=Scripts.rxdata\n");
    let run = go(&mut fake, &["susanoo"]);
    assert_eq!(run.messages.len(), 1);
    assert!(run.messages[0].starts_with("Failed to parse mkxp.json : "));
    assert!(!run.settings.vsync);
}

#[test]
fn a_file_that_is_not_an_object_is_an_empty_object() {
    let mut fake = Fake::new()
        .file("mkxp.json", "[1, 2]")
        .file("Game.ini", "[Game]\nTitle=T\nScripts=Scripts.rxdata\n");
    let run = go(&mut fake, &["susanoo"]);
    assert!(run.messages.is_empty());
    assert!(run.raw.contains("\"fullscreen\":false"));
}

#[test]
fn a_value_of_another_type_is_rejected_and_reported() {
    let mut fake = Fake::new()
        .file("mkxp.json", "{debugMode: \"yes\", vsync: true}")
        .file("Game.ini", "[Game]\nTitle=T\nScripts=Scripts.rxdata\n");
    let run = go(&mut fake, &["susanoo"]);
    assert!(!run.settings.debug_mode);
    assert!(run.settings.vsync);
    assert_eq!(
        run.messages,
        vec!["Invalid variable in configuration:  debugMode".to_string()]
    );
}

#[test]
fn a_number_replaces_a_number_and_a_null_default_takes_anything() {
    let mut fake = Fake::new()
        .file("mkxp.json", "{fontScale: 2, fixedFramerate: 30.9}")
        .file("Game.ini", "[Game]\nTitle=T\nScripts=Scripts.rxdata\n");
    let run = go(&mut fake, &["susanoo"]);
    assert_eq!(run.settings.font_scale, 2.0);
    assert_eq!(run.settings.fixed_framerate, 30);
    assert!(run.messages.is_empty());
}

#[test]
fn binding_names_merge_only_from_the_game_file() {
    let mut fake = Fake::new()
        .file("mkxp.json", "{bindingNames: {a: \"Jump\", b: 5}}")
        .file("/host.json", "{bindingNames: {c: \"Host\"}}")
        .file("Game.ini", "[Game]\nTitle=T\nScripts=Scripts.rxdata\n");
    let run = go(&mut fake, &["susanoo", "--mkxpz-config=/host.json"]);
    assert_eq!(run.settings.binding_names[0], text("Jump"));
    assert_eq!(run.settings.binding_names[1], text("B"));
    assert_eq!(
        run.settings.binding_names[2],
        text("C"),
        "the host's object is not merged"
    );
    assert_eq!(
        run.messages,
        vec!["Invalid variable in configuration: bindingNames . b".to_string()]
    );
}

#[test]
fn string_lists_take_an_array_and_lowercase_where_the_engine_does() {
    let mut fake = Fake::new().file(
        "mkxp.json",
        "{solidFonts: [\"Arial\", 3, \"MS Gothic\"], fontSub: [\"Verdana\"], \
         RTP: [\"Standard\"], rubyLoadpath: [\"Lib\"], preloadScript: [\"a.rb\"]}",
    );
    let run = go(&mut fake, &["susanoo"]);
    let s = &run.settings;
    assert_eq!(s.solid_fonts, vec![text("arial"), text("ms gothic")]);
    assert_eq!(s.font_subs, vec![text("verdana")]);
    assert_eq!(s.rtps, vec![text("Standard")]);
    assert_eq!(s.ruby_loadpaths, vec![text("Lib")], "not lowercased");
    assert_eq!(s.preload_scripts, vec![text("a.rb")]);
}

#[test]
fn a_single_string_for_a_list_option_is_rejected_by_the_merge() {
    // The default is an array, so the merge refuses another type; the
    // engine's one-string branch is reached only for a list it did not merge.
    let mut fake = Fake::new()
        .file("mkxp.json", "{fontSub: \"Verdana\", RTP: \"Standard\"}")
        .file("Game.ini", "[Game]\nTitle=T\nScripts=Scripts.rxdata\n");
    let run = go(&mut fake, &["susanoo"]);
    assert!(run.settings.font_subs.is_empty());
    assert!(run.settings.rtps.is_empty());
    assert_eq!(
        run.messages,
        // The rejected keys come in one message, in key order.
        vec!["Invalid variable in configuration:  RTP, fontSub".to_string()]
    );
}

// ---------------------------------------------------------------------------
// The clamps and the environment.

#[test]
fn the_counts_and_the_version_are_clamped() {
    let mut fake = Fake::new().file(
        "mkxp.json",
        "{rgssVersion: 7, SESourceCount: 0, BGMTrackCount: 99}",
    );
    let run = go(&mut fake, &["susanoo"]);
    assert_eq!(run.settings.rgss_version, 3);
    assert_eq!(run.settings.se_source_count, 1);
    assert_eq!(run.settings.bgm_track_count, 16);
    let mut fake = Fake::new().file(
        "mkxp.json",
        "{rgssVersion: -1, SESourceCount: 100, BGMTrackCount: 0}",
    );
    let run = go(&mut fake, &["susanoo"]);
    assert_eq!(
        run.settings.rgss_version, 0,
        "the engine clamps, it does not guess"
    );
    assert_eq!(run.settings.se_source_count, 64);
    assert_eq!(run.settings.bgm_track_count, 1);
}

#[test]
fn the_console_follows_debug_unless_the_environment_says_otherwise() {
    let mut fake = Fake::new();
    assert!(!go(&mut fake, &["susanoo"]).settings.win_console);
    assert!(go(&mut fake, &["susanoo", "debug"]).settings.win_console);
    let mut fake = Fake::new().var("MKXPZ_WINDOWS_CONSOLE", "1");
    assert!(go(&mut fake, &["susanoo"]).settings.win_console);
    let mut fake = Fake::new().var("MKXPZ_WINDOWS_CONSOLE", "0");
    assert!(!go(&mut fake, &["susanoo", "debug"]).settings.win_console);
    let mut fake = Fake::new().var("MKXPZ_WINDOWS_CONSOLE", "yes");
    assert!(
        go(&mut fake, &["susanoo", "debug"]).settings.win_console,
        "junk is the default"
    );
}

#[test]
fn the_folder_selection_needs_the_environment_flag() {
    let mut fake = Fake::new();
    assert!(!go(&mut fake, &["susanoo"]).settings.manual_folder_select);
    let mut fake = Fake::new().var("MKXPZ_FOLDER_SELECT", "1");
    assert!(go(&mut fake, &["susanoo"]).settings.manual_folder_select);
    let mut fake = Fake::new().var("MKXPZ_FOLDER_SELECT", "true");
    assert!(!go(&mut fake, &["susanoo"]).settings.manual_folder_select);
}

#[test]
fn a_window_title_given_in_the_options_is_not_replaced() {
    let mut fake = Fake::new()
        .file("mkxp.json", "{windowTitle: \"Shown\"}")
        .file("Game.ini", "[Game]\nTitle=Real\nScripts=Scripts.rxdata\n");
    let run = go(&mut fake, &["susanoo"]);
    assert_eq!(run.settings.window_title, text("Shown"));
    assert_eq!(run.settings.game_title, text("Real"));
}

#[test]
fn editor_flags_and_launch_arguments_reach_the_settings() {
    let mut fake = Fake::new();
    let run = go(&mut fake, &["susanoo", "btest", "--x"]);
    assert!(run.settings.editor_battle_test);
    assert_eq!(run.settings.launch_args, vec![text("btest"), text("--x")]);
}

// ---------------------------------------------------------------------------
// The ABI helpers.

#[test]
fn no_resolution_answers_every_field_neutrally() {
    // SAFETY: every entry point takes the user pointer and plain values.
    unsafe {
        assert_eq!(c_number(std::ptr::null_mut(), field::RGSS_VERSION), 0);
        assert_eq!(c_count(std::ptr::null_mut(), field::LAUNCH_ARGS), 0);
        assert_eq!(c_message_count(std::ptr::null_mut()), 0);
        assert_eq!(c_raw(std::ptr::null_mut()), 0);
        let text = c_text(std::ptr::null_mut(), field::WINDOW_TITLE);
        assert!(text.is_null());
    }
}

#[test]
fn the_fields_the_engine_reads_answer_from_the_resolution() {
    let mut fake = Fake::new()
        .file(
            "mkxp.json",
            "{fullscreen: true, displayFPS: true, windowTitle: \"Shown\", \
              launchArgs: [\"a\"], RTP: [\"rtp\"]}",
        )
        .file("Game.ini", "[Game]\nTitle=Real\nScripts=Scripts.rxdata\n");
    let (settings, messages, root) = resolve_with(
        &mut fake,
        &[text("susanoo"), text("--one")],
        FEATURE_EXTRA_SHADERS,
    );
    let resolution = Resolution::new(settings, messages, root);
    assert_eq!(resolution.number(field::FULLSCREEN), 1);
    assert_eq!(resolution.number(field::DISPLAY_FPS), 1);
    assert_eq!(resolution.number(field::PRINT_FPS), 0);
    assert_eq!(resolution.number(field::RGSS_VERSION), 1);
    assert_eq!(
        resolution.text(field::GAME_TITLE).to_str().unwrap(),
        "Real",
        "Game.ini names the game"
    );
    assert_eq!(
        resolution.text(field::WINDOW_TITLE).to_str().unwrap(),
        "Shown"
    );
    assert_eq!(resolution.count(field::LAUNCH_ARGS), 1);
    assert_eq!(
        resolution
            .item(field::LAUNCH_ARGS, 0)
            .unwrap()
            .to_str()
            .unwrap(),
        "--one"
    );
    assert!(resolution.item(field::LAUNCH_ARGS, 1).is_none());
}

#[test]
fn the_two_fields_the_engine_writes_are_written() {
    let mut fake = Fake::new().file("Game.ini", "[Game]\nTitle=Real\nScripts=Scripts.rxdata\n");
    let (settings, messages, root) =
        resolve_with(&mut fake, &[text("susanoo")], FEATURE_EXTRA_SHADERS);
    let mut resolution = Resolution::new(settings, messages, root);
    assert_eq!(resolution.number(field::SYNC_TO_REFRESHRATE), 0);

    // MKXPZ_STARTUP_NO_SYNC's write: the display has no refresh rate.
    resolution.set_number(field::SYNC_TO_REFRESHRATE, 1);
    assert_eq!(resolution.number(field::SYNC_TO_REFRESHRATE), 1);
    assert!(resolution.settings.sync_to_refreshrate);

    resolution.set_text(field::WINDOW_TITLE, b"Renamed");
    assert_eq!(
        resolution.text(field::WINDOW_TITLE).to_str().unwrap(),
        "Renamed"
    );
    assert_eq!(resolution.settings.window_title, text("Renamed"));
}
