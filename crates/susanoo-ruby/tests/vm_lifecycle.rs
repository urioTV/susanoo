//! The VM's lifecycle in a real Ruby: the bring-up (`ARGV`, `$:`, the default
//! encodings) and the teardown (`ruby_cleanup`).
//!
//! This is the durable referee for the half of `mriBindingExecute` that moved
//! to `susanoo_ruby::vm` (`docs/cpp-free.md`, "The VM"), independent of the
//! engine: no host table is installed and no class is defined. The `at_exit`
//! block is the teardown's witness — it may only run inside `ruby_cleanup`, so
//! the file it writes after `Vm::finish` proves the cleanup happened.
//!
//! One VM per process, so this file holds one test.

use std::fs;

use susanoo_ruby::vm::{Options, Vm};

#[test]
fn the_vm_brings_argv_load_path_and_encodings_up_and_cleans_up() {
    let marker =
        std::env::temp_dir().join(format!("susanoo-vm-lifecycle-{}.txt", std::process::id()));
    let _ = fs::remove_file(&marker);
    let marker = marker.display().to_string();

    let options = Options {
        // The C++ pushed every launch argument and then ran `uniq!`.
        launch_args: vec![b"alpha".to_vec(), b"alpha".to_vec(), b"beta".to_vec()],
        load_paths: vec![
            b"/tmp/susanoo-loadpath-one".to_vec(),
            b"/tmp/susanoo-loadpath-two".to_vec(),
        ],
        ..Options::default()
    };
    let vm = Vm::start(&options).expect("the VM starts");
    let ruby = vm.ruby();

    let argv: Vec<String> = ruby.eval("ARGV").expect("ARGV");
    assert_eq!(argv, ["alpha", "beta"]);

    // `rb_gv_get(":").clear`, then one push per configured path: `$:` is exactly
    // those paths, in order (no interpreter defaults survive).
    let load_path: Vec<String> = ruby.eval("$:").expect("$:");
    assert_eq!(
        load_path,
        ["/tmp/susanoo-loadpath-one", "/tmp/susanoo-loadpath-two"]
    );

    // `rb_enc_set_default_internal`/`_external` with UTF-8.
    let internal: String = ruby
        .eval("Encoding.default_internal.name")
        .expect("default_internal");
    let external: String = ruby
        .eval("Encoding.default_external.name")
        .expect("default_external");
    assert_eq!(internal, "UTF-8");
    assert_eq!(external, "UTF-8");

    // The teardown's witness: an `at_exit` block runs only in `ruby_cleanup`.
    ruby.eval::<magnus::Value>(&format!("at_exit {{ File.write({marker:?}, 'cleaned') }}"))
        .expect("at_exit");
    assert!(
        !std::path::Path::new(&marker).exists(),
        "at_exit ran before ruby_cleanup"
    );

    vm.finish();
    assert_eq!(
        fs::read_to_string(&marker).expect("the at_exit file"),
        "cleaned"
    );
    let _ = fs::remove_file(&marker);
}
