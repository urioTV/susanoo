# The companion's battle picks, as a real game's battle scene takes them.
#
# PokeDaisy's preload (pokedaisy_companion.rb) is the publisher: its hooks round pbCommandMenuEx / pbFightMenu publish the
# snapshot with the menu that is waiting (PokeDaisyCompanion.menu / menu_battler / menu_id, and the battle it belongs to
# as PokeDaisyCompanion.battle.object_id), and it takes a pick from the channel into its own hand on every frame. This
# fixture is only the consumer: its battle scene asks the channel for a pick for the menu it is showing
#
#   SusanooCompanionChannel.take_action(frame, battle_id, menu, battler, menu_id)
#
# and applies the answer as if the player had used the window: the cursor and the window's answer are set directly, and
# nothing is pressed through Input. The context has to be the preload's own, because that is what the host matches a
# pick against (the channel's token comes from it); a pick the preload already took is used from there.
#
# Without a channel (mkxp-z, a core without the companion, a preload that isn't loaded) every call here is nil and the
# windows read Input exactly as before.
module FixturePicks
  PROTOCOL = 1 # SusanooCompanionChannel.protocol this fixture speaks (PokeDaisyCompanion::CHANNEL_PROTOCOL)

  class << self
    # Both halves of a pick: the channel, and the preload whose context the host matches the pick with.
    def available?
      return @available unless @available.nil?
      @available = defined?(::SusanooCompanionChannel) && defined?(::PokeDaisyCompanion) &&
                   ::SusanooCompanionChannel.respond_to?(:take_action) && ::SusanooCompanionChannel.respond_to?(:publish) &&
                   (!::SusanooCompanionChannel.respond_to?(:protocol) || ::SusanooCompanionChannel.protocol == PROTOCOL)
    rescue Exception
      @available = false
    end

    # The preload's live context for the menu that is waiting: [battle id, menu, battler, menu id], or nil.
    def context
      return nil unless available?
      battle = PokeDaisyCompanion.battle
      menu = PokeDaisyCompanion.menu
      return nil unless battle && menu
      [battle.object_id, menu.to_s, PokeDaisyCompanion.menu_battler, PokeDaisyCompanion.menu_id]
    rescue Exception
      nil
    end

    # Enters a menu stage: the preload's context names it (its hooks do that for a stage they wrapped; a stage entered
    # after a BACK is named here), and the snapshot goes out at once so the panel can pick without waiting for the
    # preload's own tick (15 frames).
    def enter(stage, battler)
      return false unless available?
      name = stage.to_s
      PokeDaisyCompanion.menu_enter(name, battler) unless PokeDaisyCompanion.menu == name
      PokeDaisyCompanion.publish(PokeDaisyCompanion.j(PokeDaisyCompanion.snapshot))
      true
    rescue Exception
      false
    end

    # A pick for the waiting menu, consumed: {kind:, index:}. nil when there is none (or no channel at all).
    def take
      return nil unless available?
      # The preload takes from the channel before this loop runs (inside Graphics.update); its pick is ours to apply,
      # dropped here so the preload's own menu code never presses a key for it as well.
      held = PokeDaisyCompanion.pick
      if held
        PokeDaisyCompanion.drop_pick
        return { kind: held[:kind], index: held[:arg] }
      end
      battle_id, menu, battler, menu_id = context
      return nil unless battle_id && menu
      pick = ::SusanooCompanionChannel.take_action(Graphics.frame_count, battle_id, menu, battler, menu_id)
      pick && { kind: pick[:kind], index: pick[:index] }
    rescue Exception
      nil
    end

    # What a pick means for the window waiting: [:action, command] at the command stage (0 FIGHT, 1 BAG, 2 POKEMON,
    # 3 RUN), [:fight, move] or [:back, nil] at the fight stage. Logged as PKFIX: PICK; a pick that does not fit the
    # stage is dropped and logged instead.
    def answer(stage, pick)
      kind = pick[:kind].to_s
      index = pick[:index]
      given = kind # what the panel sent, for the marker below (a switch is applied as POKEMON)
      case stage
      when :command
        if kind == "switch" # the panel's SWITCH button is the POKEMON command, as the preload maps it
          kind = "action"
          index = 2
        end
        fits = kind == "action" && index.is_a?(Integer) && index.between?(0, 3)
      when :fight
        fits = kind == "back" || (kind == "fight" && index.is_a?(Integer) && index >= 0)
      else
        fits = false
      end
      unless fits
        System.puts("PKFIX: INFO pick ignored kind=#{given} index=#{index.inspect} menu=#{stage}")
        return nil
      end
      System.puts("PKFIX: PICK kind=#{given} index=#{index.inspect} menu=#{stage}")
      [kind.to_sym, index]
    end
  end
end
