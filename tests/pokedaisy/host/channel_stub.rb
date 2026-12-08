# A synthetic SusanooCompanionChannel for host runs: the core's channel does not run here, so this stands in for it with
# the same three things the fixture uses (protocol, publish, take_action) and the same rule the real one applies - a pick
# is only answered while the context it is asked with is the one last published (battle, menu, battler, menu entry).
#
# The picks a run makes are scripted per menu, one per menu entry (menu_id): the command window's FIGHT (0), a BACK out
# of the fight window, FIGHT again, then the second move (1). That is what tapping the panel does on the device.
#
# Every publish and every answered or refused pick is one JSON line in FIXTURE_CHANNEL_LOG; every published snapshot's
# JSON goes to FIXTURE_SNAP in the shape host/run.rb writes from the mailbox, so the same checks read either one.
require "json"

module SusanooCompanionChannel
  PROTOCOL = 1

  SCRIPT = {
    "command" => [{ kind: :action, index: 0 }, { kind: :action, index: 0 }],
    "fight" => [{ kind: :back, index: nil }, { kind: :fight, index: 1 }],
  }.freeze

  class << self
    def protocol
      PROTOCOL
    end

    def publish(data, protocol, frame, battle_id, menu, battler, menu_id)
      @presented = { "battle_id" => battle_id, "menu" => menu.to_s, "battler" => battler, "menu_id" => menu_id }
      log("publish", @presented.merge("protocol" => protocol, "bytes" => data.to_s.bytesize))
      snapshot(frame, data)
      nil
    end

    # The pick for this menu entry, once; nil after that, and nil for any context the last publish did not name.
    def take_action(frame, battle_id, menu, battler, menu_id)
      shown = @presented
      if shown.nil? || shown["battle_id"] != battle_id || shown["menu"] != menu.to_s ||
         shown["battler"] != battler || shown["menu_id"] != menu_id
        # The preload asks every frame, the field and the battle's end included (no battle, no menu): only an ask that
        # claims a menu, for a context the host never showed, is worth a line - that one would be a bug in the fixture.
        if shown && !menu.to_s.empty?
          log("refused", "battle_id" => battle_id, "menu" => menu.to_s, "battler" => battler, "menu_id" => menu_id,
                         "presented" => shown)
        end
        return nil
      end
      entry = [menu.to_s, menu_id]
      return nil if (@answered ||= {}).key?(entry)
      queue = SCRIPT[menu.to_s] || []
      pick = queue[(@served ||= Hash.new(0))[menu.to_s]]
      return nil unless pick
      @served[menu.to_s] += 1
      @answered[entry] = true
      log("serve", "kind" => pick[:kind].to_s, "index" => pick[:index], "menu" => menu.to_s, "menu_id" => menu_id)
      { kind: pick[:kind], index: pick[:index] }
    end

    private

    def log(event, fields)
      path = ENV["FIXTURE_CHANNEL_LOG"]
      return unless path
      File.open(path, "a") { |f| f.puts(JSON.generate({ "event" => event }.merge(fields))) }
    end

    def snapshot(frame, data)
      path = ENV["FIXTURE_SNAP"]
      return unless path
      File.open(path, "a") { |f| f.puts(JSON.generate({ "frame" => frame, "json" => data.to_s })) }
    end
  end
end
