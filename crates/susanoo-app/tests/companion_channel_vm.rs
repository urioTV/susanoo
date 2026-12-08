//! The PokeDaisy channel's Ruby side, in a real VM: the opted-in install defines
//! `SusanooCompanionChannel` and not the launcher's `SusanooHost`, and the
//! preload's calls return what the channel's rules say, on the game thread.
//!
//! One VM per process, so this file holds one test.

use std::time::Instant;

use susanoo::companion;
use susanoo::companion::channel::{Action, Kind};
use susanoo_ruby::vm::{Options, Vm};

/// A stand-in for the app's preload: it makes the calls a real preload makes
/// (publish each frame, take a pick before the game's menus) and records what
/// came back, so the test can read it.
const PRELOAD: &str = r#"
module ChannelProbe
  RESULTS = {}
end
ChannelProbe::RESULTS[:protocol] = SusanooCompanionChannel.protocol
ChannelProbe::RESULTS[:publish_ok] = SusanooCompanionChannel.publish(
  '{"v":9,"frame":10,"party":[{}],"battle":{"menu":"fight","menuBattler":0,"player":[{"index":0,"moves":[{},{}]}]}}',
  1, 10, 7, "fight", 0, 1)
ChannelProbe::RESULTS[:publish_wrong_protocol] = SusanooCompanionChannel.publish("{}", 2, 10, nil, nil, nil, nil)
ChannelProbe::RESULTS[:publish_not_object] = SusanooCompanionChannel.publish("[]", 1, 10, nil, nil, nil, nil)
ChannelProbe::RESULTS[:publish_negative_frame] = SusanooCompanionChannel.publish("{}", 1, -1, nil, nil, nil, nil)
ChannelProbe::RESULTS[:take_nothing] = SusanooCompanionChannel.take_action(10, 7, "fight", 0, 1)
"#;

#[test]
fn the_opted_in_preload_gets_the_channel_and_no_launcher_companion() {
    companion::enable_pokedaisy_preload(PRELOAD.to_string());
    let vm = Vm::start(&Options::default()).expect("the VM starts");
    let ruby = vm.ruby();
    companion::install(ruby).expect("the opted-in install");

    let absent: bool = ruby.eval("defined?(SusanooHost) == nil").expect("defined?");
    assert!(
        absent,
        "the launcher's SusanooHost stays out of an opted-in VM"
    );

    let protocol: i64 = ruby
        .eval("ChannelProbe::RESULTS[:protocol]")
        .expect("protocol");
    assert_eq!(protocol, 1);
    let published: bool = ruby
        .eval("ChannelProbe::RESULTS[:publish_ok]")
        .expect("publish");
    assert!(published, "a valid snapshot is stored");
    for key in [
        "publish_wrong_protocol",
        "publish_not_object",
        "publish_negative_frame",
    ] {
        let refused: bool = ruby
            .eval(&format!("ChannelProbe::RESULTS[:{key}] == false"))
            .expect(key);
        assert!(refused, "{key} is refused, not raised");
    }
    let nothing: bool = ruby
        .eval("ChannelProbe::RESULTS[:take_nothing].nil?")
        .expect("take");
    assert!(nothing, "no pick, no Hash");

    // The host side (Rust, the C-ABI's own path) picks in the menu the game shows.
    let token = companion::channel::shared().token();
    companion::channel::shared()
        .submit(
            &companion::channel::Pick {
                action: Action {
                    kind: Kind::Fight,
                    index: 1,
                },
                token,
                battle_id: 7,
                battler: Some(0),
                menu: "fight".to_string(),
            },
            Instant::now(),
        )
        .expect("the panel's pick is accepted");

    // The game takes it on its own thread: a typed Hash, once, symbols and all.
    let shape: String = ruby
        .eval(
            r#"
            pick = SusanooCompanionChannel.take_action(12, 7, "fight", 0, 1)
            again = SusanooCompanionChannel.take_action(12, 7, "fight", 0, 1)
            [pick[:kind].class, pick[:kind], pick[:index], pick.keys.sort.inspect, again.inspect].join(" ")
            "#,
        )
        .expect("take");
    assert_eq!(shape, "Symbol fight 1 [:index, :kind] nil");

    // A new menu entry of the same menu is a new incarnation: a pick made for the
    // old one never reaches it.
    let stale = companion::channel::Pick {
        action: Action {
            kind: Kind::Fight,
            index: 0,
        },
        token,
        battle_id: 7,
        battler: Some(0),
        menu: "fight".to_string(),
    };
    companion::channel::shared()
        .submit(&stale, Instant::now())
        .expect("accepted");
    let refused: bool = ruby
        .eval(
            r#"
            SusanooCompanionChannel.publish('{"v":9,"party":[{}],"battle":{"menu":"fight","menuBattler":0,"player":[{"index":0,"moves":[{},{}]}]}}', 1, 13, 7, "fight", 0, 2)
            SusanooCompanionChannel.take_action(13, 7, "fight", 0, 2).nil?
            "#,
        )
        .expect("re-entry");
    assert!(
        refused,
        "the re-entered menu (entry 2) does not take entry 1's pick"
    );

    // A pick for another battle is dropped, not kept for the next one.
    let token = companion::channel::shared().token();
    let other = companion::channel::Pick {
        action: Action {
            kind: Kind::Fight,
            index: 0,
        },
        token,
        battle_id: 7,
        battler: Some(0),
        menu: "fight".to_string(),
    };
    companion::channel::shared()
        .submit(&other, Instant::now())
        .expect("accepted in battle 7");
    let dropped: bool = ruby
        .eval("SusanooCompanionChannel.take_action(14, 8, 'fight', 0, 2).nil?")
        .expect("another battle");
    assert!(dropped);
}
