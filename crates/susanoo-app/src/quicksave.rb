# Susanoo's quick save: the game's Ruby-level state, taken and restored at a
# frame boundary on the game's own thread.
#
# A libretro core (`retro_serialize`/`retro_unserialize`) asks `SusanooState` for
# a capture or a restore; this script serves the request from the
# `Graphics.update` hook at the end of the file, when the game is on the field
# and no battle, message, menu, event or transition is running. Nothing else
# calls into the game, and every failure is reported to the core as a code,
# never raised into the game (each step rescues its own errors).
#
# A game that needs its own policy — what is safe, what else is state, how the
# scene comes back — defines `SusanooQuickSaveGame` with any of `field_free?`,
# `extra_globals` and `rebuild` before its scripts run (a preload does).
# Without it the defaults below are the stock RPG Maker XP / VX / VX Ace ones.
module SusanooQuickSave
  # The shape of the payload this script writes. The core's own container has a
  # format version of its own (`docs/libretro.md`).
  VERSION = 1

  # The globals of the stock engines and the usual Essentials forks. Every
  # `$game_*` global is captured as well (see `globals`), and a game may add its
  # own names through `SusanooQuickSaveGame.extra_globals`.
  ESSENTIALS = %w[
    $PokemonGlobal $PokemonBag $PokemonStorage $PokemonSystem $PokemonMap
    $PokemonTemp $player $Trainer $bag $stats
  ].freeze

  # Without these a capture is refused: a state that cannot rebuild the map and
  # the party is not a save state.
  REQUIRED = %w[$game_map $game_player $game_party $game_system].freeze

  # A global's name, as `eval` may see it: one `$`, a letter or `_`, then word
  # characters. Nothing else ever reaches `eval` below.
  NAME = /\A\$[A-Za-z_][A-Za-z0-9_]*\z/

  module_function

  # Whether the game defined the optional policy module's `name`.
  def game_hook?(name)
    defined?(SusanooQuickSaveGame) && SusanooQuickSaveGame.respond_to?(name)
  rescue Exception
    false
  end

  # The names captured: every `$game_*` global the game has, the Essentials
  # names and whatever the game's policy adds. Names are the only thing
  # `eval`ed, and only when they are shaped like a global (NAME).
  def globals
    names = global_variables.map(&:to_s).select { |name| name.start_with?("$game_") }
    names.concat(ESSENTIALS)
    begin
      names.concat(Array(SusanooQuickSaveGame.extra_globals).map(&:to_s)) if game_hook?(:extra_globals)
    rescue Exception
      # A policy that raises adds nothing; the default set is still whole.
    end
    names.uniq.select { |name| NAME.match?(name) }
  end

  def defined_global?(name)
    global_variables.include?(name.to_sym)
  rescue Exception
    false
  end

  # A global's value. `name` passed NAME and is the whole expression.
  def read_global(name)
    eval(name)
  end

  # Assigns a global. `eval` runs in this method's binding, so `value` — the
  # argument — is the expression it assigns.
  def write_global(name, value)
    eval("#{name} = value")
  end

  def truthy?(object, method)
    object.respond_to?(method) && !!object.__send__(method)
  rescue Exception
    false
  end

  # The game's own policy when it has one, the stock one otherwise. A state is
  # only taken or restored while the player walks the map with nothing in the
  # way: a battle, a message, a menu, a running event or a transition is not a
  # frame a state can be rebuilt from.
  def field_free?
    return SusanooQuickSaveGame.field_free? == true if game_hook?(:field_free?)

    default_field_free?
  end

  def default_field_free?
    return false unless defined?(Scene_Map)
    scene = (defined?($scene) && $scene) || nil
    return false unless scene.is_a?(Scene_Map)
    temp = (defined?($game_temp) && $game_temp) || nil
    if temp
      return false if truthy?(temp, :in_battle)
      return false if truthy?(temp, :battle_calling)
      return false if truthy?(temp, :menu_calling)
      return false if truthy?(temp, :in_menu)
      return false if truthy?(temp, :message_window_showing)
      return false if truthy?(temp, :transition_processing)
      return false if truthy?(temp, :player_transferring)
    end
    message = (defined?($game_message) && $game_message) || nil
    return false if message && truthy?(message, :visible)
    map = (defined?($game_map) && $game_map) || nil
    return false if map.nil?
    interpreter = map.respond_to?(:interpreter) ? map.interpreter : nil
    return false if interpreter && truthy?(interpreter, :running?)
    true
  end

  # Everything this state holds, as a Hash of global names to values. Values are
  # the game's own objects: one `Marshal.dump` of the whole Hash keeps the
  # objects they share shared, exactly as the game's own save does.
  def collect
    values = {}
    globals.each do |name|
      next unless defined_global?(name)
      values[name] = read_global(name)
    end
    values
  end

  # One Marshal dump of the state: the version, the globals and the names left
  # out. One dump keeps the objects the globals share shared, exactly as the
  # game's own save does.
  def dump(values, skipped)
    Marshal.dump({ "version" => VERSION, "globals" => values, "skipped" => skipped })
  end

  # The payload, and the names left out. A global that cannot be marshalled (a
  # graphics cache, a Proc) is left out and reported: it is not part of the
  # game's state, and the rest must still load. The caller has already checked
  # that every REQUIRED global is there.
  def payload(values)
    skipped = []
    begin
      return [dump(values, skipped), skipped]
    rescue Exception
      # Which globals cannot be marshalled? One test each, then one dump of the
      # rest: the shared objects of the globals that remain stay shared.
      values.each do |name, value|
        begin
          Marshal.dump(value)
        rescue Exception
          skipped << name
        end
      end
      skipped.each { |name| values.delete(name) }
      [dump(values, skipped), skipped]
    end
  end

  def capture
    unless field_free?
      SusanooState.fail(SusanooState::NOT_SAFE, "not on the field")
      return
    end
    values = collect
    # A nil global is not a state either: the game has not set the map or the
    # party up yet (a title screen), so there is nothing to resume.
    missing = REQUIRED.select { |name| values[name].nil? }
    unless missing.empty?
      SusanooState.fail(SusanooState::NO_STATE, "no game state (#{missing.join(' ')} is not set)")
      return
    end
    begin
      bytes, skipped = payload(values)
    rescue Exception => error
      SusanooState.fail(SusanooState::CAPTURE_FAILED, "#{error.class}: #{error.message}")
      return
    end
    SusanooState.deliver(bytes, skipped.join(" "))
  end

  # Restores the payload, then rebuilds the scene. A payload this version cannot
  # read, or one without the required globals, is refused before anything is
  # assigned: a half-restored game is worse than a refused state.
  def restore(payload)
    unless field_free?
      SusanooState.fail(SusanooState::NOT_SAFE, "not on the field")
      return
    end
    begin
      data = Marshal.load(payload)
    rescue Exception => error
      SusanooState.fail(SusanooState::RESTORE_FAILED, "unreadable: #{error.class}: #{error.message}")
      return
    end
    values = data.is_a?(Hash) ? data["globals"] : nil
    unless data.is_a?(Hash) && data["version"] == VERSION && values.is_a?(Hash)
      SusanooState.fail(SusanooState::RESTORE_FAILED, "not a quick save of version #{VERSION}")
      return
    end
    missing = REQUIRED.select { |name| values[name].nil? }
    unless missing.empty?
      SusanooState.fail(SusanooState::RESTORE_FAILED, "the state lacks #{missing.join(' ')}")
      return
    end
    begin
      values.each do |name, value|
        write_global(name, value) if NAME.match?(name)
      end
      rebuild
    rescue Exception => error
      SusanooState.fail(SusanooState::RESTORE_FAILED, "#{error.class}: #{error.message}")
      return
    end
    SusanooState.restored
  end

  # The map comes back with the game's own scene: the stock engines leave their
  # current scene as soon as `$scene` is another object, so a new `Scene_Map`
  # takes over at the next frame. A game whose scene needs more (Essentials'
  # interpreters, a menu scene, an engine of its own) overrides this.
  def rebuild
    if game_hook?(:rebuild)
      SusanooQuickSaveGame.rebuild
      return
    end
    $scene = Scene_Map.new
  end

  # One frame's request, if the core made one.
  def tick
    case SusanooState.request
    when SusanooState::CAPTURE then capture
    when SusanooState::RESTORE then restore(SusanooState.payload)
    end
  rescue Exception => error
    SusanooState.fail(SusanooState::CAPTURE_FAILED, "#{error.class}: #{error.message}")
  end
end

# The hook: at the start of a frame, before the game's own update for it, the
# request is served. Installed once per VM; a hook from an earlier script must
# not stack.
if defined?(Graphics) && Graphics.respond_to?(:update)
  class << Graphics
    unless method_defined?(:susanoo_update_without_quicksave)
      alias_method :susanoo_update_without_quicksave, :update
      def update
        SusanooQuickSave.tick
        susanoo_update_without_quicksave
      end
    end
  end
end
