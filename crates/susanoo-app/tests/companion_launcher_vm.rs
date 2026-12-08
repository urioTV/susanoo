//! Without the PokeDaisy opt-in, the launcher's companion installs as it always
//! did: `SusanooHost` and the companion script, and no channel module. One VM per
//! process, so this file holds one test.

use susanoo::companion;
use susanoo_ruby::vm::{Options, Vm};

#[test]
fn the_default_install_is_the_launchers_companion_and_no_channel() {
    let vm = Vm::start(&Options::default()).expect("the VM starts");
    let ruby = vm.ruby();
    companion::install(ruby).expect("the launcher's install");

    let host: bool = ruby
        .eval("defined?(SusanooHost) == 'constant'")
        .expect("SusanooHost");
    assert!(host, "the launcher's SusanooHost is defined");
    let companion_script: bool = ruby
        .eval("defined?(SusanooCompanion) == 'constant'")
        .expect("SusanooCompanion");
    assert!(
        companion_script,
        "the launcher's companion script is evaluated"
    );
    let channel: bool = ruby
        .eval("defined?(SusanooCompanionChannel).nil?")
        .expect("the channel");
    assert!(channel, "no PokeDaisy channel without the opt-in");
}
