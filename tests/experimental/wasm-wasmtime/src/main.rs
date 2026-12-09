//! `wtprobe compile <in.wasm> <out.cwasm>` precompiles for this machine's
//! target; `wtprobe run <module.cwasm> <ruby args...>` runs it with WASI p1
//! (the whole filesystem preopened as `/`).
use wasmtime::{Config, Engine, Linker, Module, Store};
use wasmtime_wasi::preview1::{self as p1, WasiP1Ctx};
use wasmtime_wasi::{DirPerms, FilePerms, WasiCtxBuilder};

fn main() -> wasmtime::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let engine = Engine::new(&Config::new())?;
    match args.get(1).map(String::as_str) {
        Some("compile") => {
            let bytes = std::fs::read(&args[2])?;
            std::fs::write(&args[3], engine.precompile_module(&bytes)?)?;
            Ok(())
        }
        Some("run") => {
            let started = std::time::Instant::now();
            // SAFETY: the file is our own artefact made by `compile` above.
            let module = unsafe { Module::deserialize_file(&engine, &args[2])? };
            let loaded = started.elapsed();
            let mut linker: Linker<WasiP1Ctx> = Linker::new(&engine);
            p1::add_to_linker_sync(&mut linker, |ctx| ctx)?;
            let mut argv = vec!["ruby".to_string()];
            argv.extend(args[3..].iter().cloned());
            let wasi = WasiCtxBuilder::new()
                .inherit_stdio()
                .args(&argv)
                .preopened_dir("/", "/", DirPerms::all(), FilePerms::all())?
                .build_p1();
            let mut store = Store::new(&engine, wasi);
            let instance = linker.instantiate(&mut store, &module)?;
            let start = instance.get_typed_func::<(), ()>(&mut store, "_start")?;
            let result = start.call(&mut store, ());
            eprintln!("load {:?}, total {:?}, {result:?}", loaded, started.elapsed());
            Ok(())
        }
        _ => {
            eprintln!("usage: wtprobe compile|run ...");
            std::process::exit(2)
        }
    }
}
