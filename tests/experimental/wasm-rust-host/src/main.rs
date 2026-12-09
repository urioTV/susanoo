//! A native Rust host for the pinned Ruby/WASI reactor, driving the RGSS
//! frame-yield fixture of `../wasm-state` one frame per `rb-eval-string-protect`
//! call, with a snapshot at a dialog frame and at a battle frame restored in
//! fresh native processes.
//!
//! Modes (one process each, exactly like the JavaScript probe):
//!
//!   probe     boot the reactor and print what it is, then exit
//!   control   steps 1..12 in one process (the reference)
//!   save1     steps 1..5, then snapshot `frames-a`
//!   resume2   restore `frames-a`, steps 6..8, then snapshot `frames-b`
//!   resume3   restore `frames-b`, steps 9..12
//!   stale     a fresh process refuses a snapshot after a resource changed
//!
//! Nothing in the repository outside this directory is touched, and the guest
//! Ruby is the sibling probe's fixture — not a copy.

mod frames;
mod host;
mod manifest;

use std::path::{Path, PathBuf};

use host::{Guest, SnapshotMeta};
use manifest::Resource;

type Fallible<T = ()> = Result<T, Box<dyn std::error::Error>>;

const DEFAULT_ROOT: &str = "/tmp/susanoo-wasm-state";
/// The guest fixture lives in the sibling probe: same Ruby, same schedule.
const GUEST_SRC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../wasm-state");

fn env_path(name: &str, default: impl FnOnce() -> String) -> PathBuf {
    PathBuf::from(std::env::var(name).unwrap_or_else(|_| default()))
}

struct Paths {
    wasm: PathBuf,
    out: PathBuf,
    src: PathBuf,
    fixtures: PathBuf,
}

impl Paths {
    fn from_env() -> Self {
        Self {
            wasm: env_path("RUBY_WASM", || format!("{DEFAULT_ROOT}/ruby+stdlib.wasm")),
            out: env_path("SPIKE_DIR", || format!("{DEFAULT_ROOT}/out-rust")),
            src: env_path("SPIKE_SRC", || GUEST_SRC.to_owned()),
            fixtures: env_path("SPIKE_FIXTURES", || format!("{DEFAULT_ROOT}/fixtures")),
        }
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("[host] FAILED: {error}");
        std::process::exit(1);
    }
}

fn run() -> Fallible {
    let mode = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "control".to_owned());
    let paths = Paths::from_env();
    std::fs::create_dir_all(&paths.out)?;
    let resources = manifest::scan(&paths.fixtures)?;
    eprintln!(
        "[host] mode={mode} wasm={} fixtures={} ({} resources)",
        paths.wasm.display(),
        paths.fixtures.display(),
        resources.len()
    );
    match mode.as_str() {
        "debug" => debug(&paths),
        "probe" => probe(&paths),
        "control" => control(&paths, &resources),
        "save1" => save1(&paths, &resources),
        "resume2" => resume2(&paths, &resources),
        "resume3" => resume3(&paths, &resources),
        "stale" => stale(&paths, &resources),
        other => Err(format!("unknown mode {other}").into()),
    }
}

/// One guest step: the whole frontend of the probe.
fn step(guest: &mut Guest, number: u32, keys: &[&str]) -> Fallible {
    guest.eval(&frames::step_source(keys), "(host step)", number)?;
    eprintln!("[host] step {number} keys={keys:?}");
    Ok(())
}

/// A guest step whose frame record is read back over the canonical ABI
/// (`rstring-ptr` on the eval's return value) instead of from stdout.
fn step_native(guest: &mut Guest, number: u32, keys: &[&str]) -> Fallible<String> {
    let source = format!("JSON.generate({})", frames::step_source(keys));
    let text = guest.eval_string(&source, "(host step)", number)?;
    eprintln!("[host] step {number} keys={keys:?} (record read over the canonical ABI)");
    Ok(text)
}

fn summary(guest: &mut Guest) -> Fallible {
    guest.eval("puts \"SUMMARY \" + Susanoo.summary", "(host summary)", 1)?;
    Ok(())
}

/// The guest prelude: the host's resource table, then the two fixture files.
fn boot_game(guest: &mut Guest, src: &Path, resources: &[Resource]) -> Fallible {
    let table = serde_json::to_string(&manifest::table(resources))?;
    guest.eval(
        &format!("SUSANOO_RESOURCE_TABLE = {table:?}"),
        "(host prelude)",
        1,
    )?;
    guest.eval_file(&src.join("game/engine_stub.rb"), "game/engine_stub.rb")?;
    guest.eval_file(&src.join("game/rgss_game.rb"), "game/rgss_game.rb")?;
    Ok(())
}

fn write_out(paths: &Paths, name: &str, text: &str) -> Fallible {
    std::fs::write(paths.out.join(format!("{name}.out")), text)?;
    Ok(())
}

/// Development aid: what the guest can actually do, one call at a time.
fn debug(paths: &Paths) -> Fallible {
    let mut guest = Guest::boot(&paths.wasm, true)?;
    eprintln!(
        "[debug] capture after ruby-init: {:?}",
        guest.capture().text()
    );
    for source in [
        "STDOUT.write(\"one\\n\")",
        "STDOUT.puts(\"two\")",
        "puts \"three\"",
        "$stdout.flush",
        "STDOUT.write(\"ruby=\" + RUBY_VERSION + \"\\n\")",
        "STDOUT.flush",
    ] {
        let mark = guest.capture().len();
        match guest.eval(source, "(debug)", 1) {
            Ok(()) => eprintln!("[debug] ok {source:?} -> {:?}", guest.capture().since(mark)),
            Err(error) => eprintln!(
                "[debug] FAIL {source:?}: {error}\n  output {:?}",
                guest.capture().since(mark)
            ),
        }
    }
    eprintln!("[debug] js calls {:?}", guest.js_calls());
    Ok(())
}

fn probe(paths: &Paths) -> Fallible {
    let started = std::time::Instant::now();
    let boot_started = std::time::Instant::now();
    let mut guest = Guest::boot(&paths.wasm, true)?;
    let boot = boot_started.elapsed();
    let (imports, exports) = guest.module_shape();
    eprintln!("[host] ruby-init done in {:.1} s", boot.as_secs_f64());
    guest.eval(
        "puts \"PROBE ruby=#{RUBY_VERSION} platform=#{RUBY_PLATFORM} os=#{RbConfig::CONFIG['host_os']}\"",
        "(host probe)",
        1,
    )?;
    print!("{}", guest.capture().text());
    eprintln!(
        "[host] module: {} imports, {} exports; wasm sha256 {}",
        imports,
        exports,
        guest.wasm_sha256()
    );
    eprintln!(
        "[host] js-bridge imports called by the guest: {:?}",
        guest.js_calls()
    );
    eprintln!("[host] total {:.1} s", started.elapsed().as_secs_f64());
    Ok(())
}

fn control(paths: &Paths, resources: &[Resource]) -> Fallible {
    let mut guest = Guest::boot(&paths.wasm, true)?;
    boot_game(&mut guest, &paths.src, resources)?;
    let mut native = Vec::new();
    for (number, keys) in frames::SCHEDULE {
        let record = step_native(&mut guest, *number, keys)?;
        native.push(serde_json::from_str::<serde_json::Value>(&record)?);
    }
    summary(&mut guest)?;
    let text = guest.capture().text();
    write_out(paths, "control", &text)?;
    let printed = frames::frames_of(&text);
    if printed.len() != frames::SCHEDULE.len() {
        return Err(format!(
            "control: {} frame boundaries, want {}",
            printed.len(),
            frames::SCHEDULE.len()
        )
        .into());
    }
    // The record the host read over the canonical ABI and the record the guest
    // printed must be the same hash: the native path is not a re-derivation.
    if native != printed {
        return Err(format!(
            "control: the natively read records differ from the printed ones:\n\
             native: {native:?}\n printed: {printed:?}"
        )
        .into());
    }
    frames::check_frames(&native, 1, "control")?;
    eprintln!(
        "[host] control ok: {} frames, records read over the canonical ABI and \
         identical to the printed ones, js-bridge calls {:?}",
        native.len(),
        guest.js_calls()
    );
    Ok(())
}

fn save1(paths: &Paths, resources: &[Resource]) -> Fallible {
    let mut guest = Guest::boot(&paths.wasm, true)?;
    boot_game(&mut guest, &paths.src, resources)?;
    for (number, keys) in frames::SCHEDULE.iter().take(5) {
        step(&mut guest, *number, keys)?;
    }
    let text = guest.capture().text();
    let records = frames::frames_of(&text);
    if records.len() != 5 {
        return Err(format!("save1: {} frame boundaries, want 5", records.len()).into());
    }
    frames::check_frames(&records, 1, "save1")?;
    write_out(paths, "stage1", &text)?;
    let mut meta = SnapshotMeta::new("frames-a");
    meta.ruby_version = guest.ruby_version();
    meta.step = 5;
    meta.suspend = "frame fiber suspended at its frame-5 yield, dialog open".to_owned();
    meta.resources = resources.to_vec();
    meta.resource_ids_held_by_guest = frames::resource_ids(&records);
    guest.snapshot(&paths.out, meta)?;
    Ok(())
}

fn resume2(paths: &Paths, resources: &[Resource]) -> Fallible {
    let mut guest = Guest::boot(&paths.wasm, false)?;
    let (meta, memory) = guest.read_snapshot(&paths.out, "frames-a")?;
    for line in manifest::re_resolve(&paths.fixtures, &meta.resources)? {
        eprintln!("{line}");
    }
    guest.restore_memory(&memory)?;
    eprintln!(
        "[host] restore frames-a: {} bytes into a fresh instance",
        memory.len()
    );
    // Stress the restore: a full GC has to scan the suspended fiber's saved
    // stack and its rescue/ensure tags, which now live in restored memory.
    guest.eval("GC.start", "(host gc)", 1)?;
    for (number, keys) in frames::SCHEDULE.iter().skip(5).take(3) {
        step(&mut guest, *number, keys)?;
    }
    let text = guest.capture().text();
    let records = frames::frames_of(&text);
    if records.len() != 3 {
        return Err(format!("resume2: {} frame boundaries, want 3", records.len()).into());
    }
    frames::check_frames(&records, 6, "resume2")?;
    let ids = frames::resource_ids(&records);
    if ids != meta.resource_ids_held_by_guest {
        return Err(format!(
            "resume2: resource ids still held by the restored guest: got {ids:?}, want {:?}",
            meta.resource_ids_held_by_guest
        )
        .into());
    }
    write_out(paths, "stage2", &text)?;
    let mut new_meta = SnapshotMeta::new("frames-b");
    new_meta.ruby_version = meta.ruby_version.clone();
    new_meta.step = 8;
    new_meta.suspend =
        "frame fiber suspended inside battle round 2, begin/rescue/ensure live".to_owned();
    new_meta.resources = resources.to_vec();
    new_meta.resource_ids_held_by_guest = ids;
    guest.snapshot(&paths.out, new_meta)?;
    Ok(())
}

fn resume3(paths: &Paths, resources: &[Resource]) -> Fallible {
    let _ = resources;
    let mut guest = Guest::boot(&paths.wasm, false)?;
    let (meta, memory) = guest.read_snapshot(&paths.out, "frames-b")?;
    for line in manifest::re_resolve(&paths.fixtures, &meta.resources)? {
        eprintln!("{line}");
    }
    guest.restore_memory(&memory)?;
    eprintln!(
        "[host] restore frames-b: {} bytes into a fresh instance",
        memory.len()
    );
    guest.eval("GC.start", "(host gc)", 1)?;
    for (number, keys) in frames::SCHEDULE.iter().skip(8) {
        step(&mut guest, *number, keys)?;
    }
    summary(&mut guest)?;
    let text = guest.capture().text();
    let records = frames::frames_of(&text);
    if records.len() != 4 {
        return Err(format!("resume3: {} frame boundaries, want 4", records.len()).into());
    }
    frames::check_frames(&records, 9, "resume3")?;
    let ids = frames::resource_ids(&records);
    if ids != meta.resource_ids_held_by_guest {
        return Err(format!(
            "resume3: resource ids still held by the restored guest: got {ids:?}, want {:?}",
            meta.resource_ids_held_by_guest
        )
        .into());
    }
    write_out(paths, "stage3", &text)?;
    Ok(())
}

fn stale(paths: &Paths, _resources: &[Resource]) -> Fallible {
    // Same snapshot, but a resource the host pinned has new bytes: the host
    // must refuse before it touches guest memory.
    let meta_path = paths.out.join("frames-a.json");
    let parsed: SnapshotMeta = serde_json::from_str(&std::fs::read_to_string(&meta_path)?)?;
    let victim = parsed
        .resources
        .first()
        .ok_or("frames-a records no resources")?
        .clone();
    let file = paths.fixtures.join(&victim.file);
    let original = std::fs::read(&file)?;
    let mut tampered = original.clone();
    tampered.extend_from_slice(b"# tampered\n");
    std::fs::write(&file, &tampered)?;
    let refusal = manifest::re_resolve(&paths.fixtures, &parsed.resources);
    std::fs::write(&file, &original)?;
    let Err(refusal) = refusal else {
        return Err("stale: the host accepted a stale resource".into());
    };
    let line = format!("HOST-REFUSED {refusal}\n");
    print!("{line}");
    write_out(paths, "stale", &line)?;
    Ok(())
}
