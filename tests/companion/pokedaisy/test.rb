# Checks PokeDaisy's preload (pokedaisy_companion.rb) against Susanoo's channel contract, with the game's objects
# stubbed. Plain Ruby, no game and no device.
#
#   ruby test.rb PRELOAD channel       the app defines SusanooCompanionChannel: publish and picks go through it
#   ruby test.rb PRELOAD legacy        no channel: the mailbox is written, as before
#   ruby test.rb PRELOAD legacy-dump   prints the mailbox's bytes after 15 frames (the default path, for diffing)
#
# The channel stub answers the way the Rust side does for the calls the preload makes (channel_ruby.rs). The real
# channel is tested in Rust, in a real VM (crates/susanoo-app/tests/companion_channel_vm.rs).

require "digest"

preload, mode = ARGV
abort "usage: ruby test.rb PRELOAD (channel|legacy|legacy-dump)" unless preload && mode

$calls = []
$failures = []

def check(name, ok)
  if ok
    puts "ok   #{name}"
  else
    puts "FAIL #{name}"
    $failures << name
  end
end

module Graphics
  class << self
    attr_reader :frame_count_value

    def frame_count = @frame_count_value ||= 0
    def frame_rate = 60

    # Essentials' Graphics.update: the preload wraps it.
    def update(*)
      @frame_count_value = frame_count + 1
    end
  end
end

module Input
  def self.trigger?(_button) = false
end

if mode == "channel"
  module SusanooCompanionChannel
    PROTOCOL = 1
    @picks = []
    @raise_on_take = false

    class << self
      attr_accessor :picks, :raise_on_take

      def protocol = PROTOCOL

      # Refuses what the Rust side refuses: another protocol, a non-object, a negative frame.
      def publish(json, protocol, frame, battle_id, menu, battler, menu_id)
        $calls << [:publish, json, protocol, frame, battle_id, menu, battler, menu_id]
        return false unless protocol == PROTOCOL && json.is_a?(String) && json.start_with?("{")
        return false unless frame.is_a?(Integer) && frame >= 0
        true
      end

      def take_action(frame, battle_id, menu, battler, menu_id)
        $calls << [:take, frame, battle_id, menu, battler, menu_id]
        raise "a broken channel" if @raise_on_take
        @picks.shift
      end
    end
  end
end

load preload

case mode
when "channel"
  15.times { Graphics.update }
  publishes = $calls.select { |c| c[0] == :publish }
  check "the snapshot is published through the channel every 15 frames", publishes.size == 1
  pub = publishes.first
  check "it carries the snapshot JSON, the protocol and the game's frame", pub && pub[1].start_with?('{"v":9') && pub[2] == 1 && pub[3] == 15
  check "with no battle, no menu, no battler and no menu entry", pub && pub[4].nil? && pub[5].nil? && pub[6].nil? && pub[7] == 0
  check "the channel is asked for a pick every frame", $calls.count { |c| c[0] == :take } == 15
  check "the mailbox is not written while the channel is there",
        PokeDaisyCompanion.instance_variable_get(:@buf).nil?

  # A pick from the panel reaches the game's own request, typed.
  SusanooCompanionChannel.picks << { kind: :fight, index: 2 }
  Graphics.update
  pick = PokeDaisyCompanion.pick
  check "a pick is handed to the game's request as the companion's own was",
        pick && pick[:kind] == :fight && pick[:arg] == 2
  check "the pick names the frame it was made on", pick && pick[:frame] == 16

  # Menu entries: each entry is counted, and a menu that keeps its battler keeps it.
  PokeDaisyCompanion.menu_enter("command", 2)
  check "a menu entry counts up and names its battler", PokeDaisyCompanion.menu_id == 1 && PokeDaisyCompanion.menu_battler == 2
  PokeDaisyCompanion.menu_enter("bag")
  check "a menu without a battler keeps the last one", PokeDaisyCompanion.menu_battler == 2 && PokeDaisyCompanion.menu_id == 2
  PokeDaisyCompanion.menu = nil

  # Battle context: the battle, the menu, its battler and its entry go with the snapshot and with every pick request.
  battle = Object.new
  PokeDaisyCompanion.battle = battle
  PokeDaisyCompanion.menu_enter("fight", 0)
  15.times { Graphics.update }
  pub = $calls.select { |c| c[0] == :publish }.last
  check "the snapshot names the battle, the menu, the battler and the entry",
        pub[4] == battle.object_id && pub[5] == "fight" && pub[6] == 0 && pub[7] == 3
  take = $calls.select { |c| c[0] == :take }.last
  check "the pick is asked with the battle, the menu, the battler and the entry",
        take[2] == battle.object_id && take[3] == "fight" && take[4] == 0 && take[5] == 3
  PokeDaisyCompanion.battle = nil
  PokeDaisyCompanion.menu = nil

  # A broken channel never raises into the game: the snapshot still goes out and the frame goes on.
  SusanooCompanionChannel.raise_on_take = true
  before = Graphics.frame_count
  15.times { Graphics.update }
  check "a channel that raises on take does not stop the game's frames", Graphics.frame_count == before + 15
  check "and the snapshot is still published", $calls.count { |c| c[0] == :publish } >= 3
  SusanooCompanionChannel.raise_on_take = false

when "legacy", "legacy-dump"
  15.times { Graphics.update }
  buffer = PokeDaisyCompanion.buffer
  if mode == "legacy-dump"
    puts Digest::SHA256.hexdigest(buffer.b)
    exit 0
  end
  check "no channel is defined", !defined?(SusanooCompanionChannel)
  check "the mailbox is written, with its magic", buffer.byteslice(0, 16) == "PKDAISY-MBX-0001"
  check "its sequence is even and its payload is a snapshot",
        buffer.byteslice(16, 4).unpack1("V").even? && buffer.byteslice(24, 6) == '{"v":9'
  check "the preload picks nothing without a channel", PokeDaisyCompanion.pick.nil?
end

exit(1) unless $failures.empty?
puts "all checks passed (#{mode})"
