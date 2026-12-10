# Susanoo's companion: a read-only snapshot of what an Essentials-based game
# already knows, for the second screen.
#
# It is evaluated by the host before the game's scripts, so the hook is in place
# when the game's own loop starts. Nothing here draws, writes files or changes
# game state: it reads a few objects and hands a Hash to SusanooHost.publish, a
# few times a second.
#
# A game that is not Essentials has no $Trainer: nothing is published, and the
# panel shows only its game page. Every read is guarded and every error is
# swallowed — the companion must never be a reason for a game to stop.
module SusanooCompanion
  # How often the snapshot is rebuilt, in seconds.
  INTERVAL = 0.4
  PARTY_LIMIT = 6
  BAG_LIMIT = 24
  # Party icons, as the game itself draws them, go here: Susanoo's data
  # directory, never the game's folder.
  ICON_DIR = "companion".freeze

  module_function

  def text(value)
    return nil if value.nil?
    string = value.to_s
    string.empty? ? nil : string
  rescue StandardError
    nil
  end

  def number(value)
    return nil if value.nil?
    Integer(value)
  rescue StandardError
    begin
      Float(value)
    rescue StandardError
      nil
    end
  end

  # Essentials: 0 male, 1 female, 2 genderless.
  def gender_of(value)
    case number(value)
    when 0 then "M"
    when 1 then "F"
    end
  end

  # What makes one icon differ from another: a different species, form, colour
  # or egg. The game decides how it looks; this only says when to redraw it.
  def icon_key(pokemon)
    parts = []
    parts << (pokemon.respond_to?(:species) ? pokemon.species.to_s : "")
    parts << (pokemon.respond_to?(:form) ? pokemon.form.to_s : "")
    parts << (pokemon.respond_to?(:spriteform_head) ? pokemon.spriteform_head.to_s : "")
    parts << (pokemon.respond_to?(:spriteform_body) ? pokemon.spriteform_body.to_s : "")
    parts << (pokemon.respond_to?(:gender) ? pokemon.gender.to_s : "")
    parts << (pokemon.respond_to?(:shiny?) && pokemon.shiny? ? "shiny" : "")
    parts << (pokemon.respond_to?(:egg?) && pokemon.egg? ? "egg" : "")
    parts.join("/")
  rescue StandardError
    ""
  end

  # Asks the game for the icon it would draw for this Pokémon — the fusion ones
  # included, since `PokemonIconSprite` builds those itself — and saves the
  # sheet as a PNG the panel can read. The answer is kept until the icon changes:
  # a snapshot every 0.4 s must not redraw anything.
  def save_icon(pokemon, index, key)
    cached = (@icons ||= {})[index]
    return cached[1] if cached && cached[0] == key
    value = build_icon(pokemon, index, key)
    @icons[index] = [key, value]
    value
  rescue StandardError
    nil
  end

  # A stable number for a key: `String#hash` is randomised per process, which
  # would give every run a new file name and defeat the cache.
  def stamp(key)
    key.bytes.reduce(0) { |acc, byte| ((acc * 31) + byte) & 0xFFFF_FFFF }.to_s(36)
  end

  def build_icon(pokemon, index, key)
    dir = icon_dir
    return nil unless dir && defined?(PokemonIconSprite)
    name = "party-#{index}-#{stamp(key)}.png"
    path = File.join(dir, name)
    sprite = nil
    begin
      sprite = PokemonIconSprite.new(pokemon, nil)
      sheet = sprite.bitmap
      return nil unless sheet && sheet.width > 0 && sheet.height > 0
      frame = sprite.src_rect.height
      frame = sheet.height if !frame || frame <= 0
      frames = [(sheet.width / frame).floor, 1].max
      sheet.to_file(path) unless File.exist?(path)
      prune_icons(dir, index, name)
      return { "icon" => name, "iconFrame" => frame, "iconFrames" => frames }
    ensure
      sprite.dispose if sprite
    end
  rescue StandardError
    nil
  end

  def icon_dir
    return @icon_dir if defined?(@icon_dir) && @icon_dir
    return nil unless defined?(System) && System.respond_to?(:data_directory)
    dir = File.join(System.data_directory, ICON_DIR)
    Dir.mkdir(dir) unless File.directory?(dir)
    @icon_dir = dir
  rescue StandardError
    nil
  end

  # Icons of a slot that now holds a different Pokémon would pile up forever.
  def prune_icons(dir, index, wanted)
    prefix = "party-#{index}-"
    Dir.children(dir).each do |file|
      next unless file.start_with?(prefix) && file.end_with?(".png")
      next if file == wanted
      File.delete(File.join(dir, file))
    rescue StandardError
      nil
    end
  rescue StandardError
    nil
  end

  def party_rows
    return [] unless defined?($Trainer) && $Trainer
    party = $Trainer.party
    return [] unless party.is_a?(Array)

    party.first(PARTY_LIMIT).each_with_index.map do |pokemon, index|
      key = icon_key(pokemon)
      icon = save_icon(pokemon, index, key)
      {
        "icon" => icon && icon["icon"],
        "iconFrame" => icon && icon["iconFrame"],
        "iconFrames" => icon && icon["iconFrames"],
        "name" => text(pokemon.name),
        "level" => number(pokemon.level),
        "hp" => number(pokemon.hp),
        "total" => number(pokemon.totalhp),
        "status" => pokemon.respond_to?(:status) ? text(pokemon.status) : nil,
        "item" => pokemon.respond_to?(:item) && pokemon.item ? text(pokemon.item.name) : nil,
        "egg" => pokemon.respond_to?(:egg?) ? !!pokemon.egg? : false,
        "gender" => pokemon.respond_to?(:gender) ? gender_of(pokemon.gender) : nil
      }
    end
  rescue StandardError
    []
  end

  # A pocket stores [item id, quantity]; item data knows the display name.
  def item_name(id)
    return text(id) unless defined?(GameData::Item) && GameData::Item.respond_to?(:get)
    item = GameData::Item.get(id)
    return text(id) unless item && item.respond_to?(:name)
    text(item.name)
  rescue StandardError
    text(id)
  end

  def bag_rows
    return [] unless defined?($PokemonBag) && $PokemonBag
    bag = $PokemonBag
    return [] unless bag.respond_to?(:pockets)
    pockets = bag.pockets
    return [] unless pockets.is_a?(Array)

    rows = []
    pockets.each_with_index do |pocket, index|
      next unless pocket.is_a?(Array)
      pocket.each do |slot|
        next unless slot.is_a?(Array)
        rows << { "name" => item_name(slot[0]), "quantity" => number(slot[1]), "pocket" => index }
        return rows if rows.length >= BAG_LIMIT
      end
    end
    rows
  rescue StandardError
    []
  end

  # The bag's pocket names as the game spells them, indexed like `pockets`.
  # Essentials 19+ has `Settings.bag_pocket_names` (pocket 1 first); older
  # releases have `pbPocketNames`, which keeps an empty slot 0.
  def pocket_names
    names =
      if defined?(Settings) && Settings.respond_to?(:bag_pocket_names)
        [nil] + Array(Settings.bag_pocket_names)
      elsif respond_to?(:pbPocketNames, true)
        Array(pbPocketNames)
      else
        []
      end
    names.map { |name| name.nil? || name.to_s.empty? ? nil : text(name) }
  rescue StandardError
    []
  end

  def frame_rate
    return nil unless defined?(Graphics) && Graphics.respond_to?(:frame_rate)
    number(Graphics.frame_rate)
  rescue StandardError
    nil
  end

  def dex_counts
    return [nil, nil] unless defined?($Trainer) && $Trainer && $Trainer.respond_to?(:pokedex)
    pokedex = $Trainer.pokedex
    return [nil, nil] unless pokedex

    seen = pokedex.respond_to?(:seen_count) ? number(pokedex.seen_count) : nil
    owned = pokedex.respond_to?(:owned_count) ? number(pokedex.owned_count) : nil
    [seen, owned]
  rescue StandardError
    [nil, nil]
  end

  def snapshot
    return nil unless defined?($Trainer) && $Trainer

    seen, owned = dex_counts
    map_name = (defined?($game_map) && $game_map.respond_to?(:name)) ? text($game_map.name) : nil
    map_id = (defined?($game_map) && $game_map.respond_to?(:map_id)) ? number($game_map.map_id) : nil
    badges =
      if $Trainer.respond_to?(:badge_count)
        number($Trainer.badge_count)
      elsif $Trainer.respond_to?(:badges)
        Array($Trainer.badges).count { |badge| badge }
      end
    frames = defined?(Graphics) && Graphics.respond_to?(:frame_count) ? number(Graphics.frame_count) : nil

    {
      "iconDir" => icon_dir,
      "game" => $Trainer.respond_to?(:name) ? text($Trainer.name) : nil,
      "party" => party_rows,
      "bag" => bag_rows,
      "map" => map_name,
      "mapId" => map_id,
      "money" => $Trainer.respond_to?(:money) ? number($Trainer.money) : nil,
      "badges" => badges,
      "frames" => frames,
      "frameRate" => frame_rate,
      "pocketNames" => pocket_names,
      "dexSeen" => seen,
      "dexOwned" => owned,
      "battle" => (defined?(SusanooBattle) ? SusanooBattle.current : nil)
    }
  rescue StandardError
    nil
  end

  def tick
    data = snapshot
    return if data.nil?
    now = Time.now.to_f
    return if @next_tick && now < @next_tick
    @next_tick = now + INTERVAL
    SusanooHost.publish(data)
  rescue StandardError
    nil
  end
end

# The battle, played from the second screen.
#
# The game asks its own windows "what will PIKACHU do?"; that question is a loop
# inside `Scene_Battle#pbCommandMenu` and `#pbFightMenu`. This module answers in
# the window's place: it publishes the choice, waits for the panel, and returns
# exactly what the window would have returned — so the game's own battle logic
# (registration, targeting, mega evolution, PP) is never duplicated. A press on
# the top screen abandons the panel for that decision and the normal window runs.
module SusanooBattle
  # How long one frame of the wait is, and how often the state is re-published
  # while nothing happens (a switch back to the top screen, a message).
  FRAME = 1.0 / 40.0

  module_function

  # Called once the game's battle classes exist (never before: it is the game's
  # own definitions that are wrapped).
  def install
    return if @installed
    return unless defined?(Scene_Battle)
    return unless Scene_Battle.instance_methods(false).include?(:pbCommandMenu)
    Scene_Battle.prepend(Commands) unless Scene_Battle.ancestors.include?(Commands)
    @installed = true
  rescue StandardError
    nil
  end

  # The two menus, replaced. `prepend` keeps the game's originals one `super`
  # away, so abandoning the panel is exact rather than a reconstruction.
  module Commands
    def pbCommandMenu(idxBattler, firstAction)
      state = SusanooBattle.command_state(self, idxBattler, firstAction)
      answer = SusanooBattle.ask(state, :command)
      return answer if answer
      super
    end

    def pbFightMenu(idxBattler, megaEvoPossible = false)
      state = SusanooBattle.move_state(self, idxBattler, megaEvoPossible)
      answer = SusanooBattle.ask(state, :move)
      return answer if answer
      super
    end
  end

  def battler_name(scene, idxBattler)
    battler = scene.battle.battlers[idxBattler]
    return nil unless battler
    text(battler.pokemon && battler.pokemon.name) || text(battler.name)
  rescue StandardError
    nil
  end

  def text(value)
    return nil if value.nil?
    string = value.to_s
    string.empty? ? nil : string
  rescue StandardError
    nil
  end

  def number(value)
    return nil if value.nil?
    Integer(value)
  rescue StandardError
    nil
  end

  def command_state(scene, idxBattler, firstAction)
    shadow = (defined?(GameData::Type) && GameData::Type.exists?(:SHADOW) && scene.battle.trainerBattle?)
    last = shadow ? "CALL" : (firstAction ? "RUN" : "CANCEL")
    {
      "kind" => "command",
      "battler" => battler_name(scene, idxBattler),
      "commands" => ["FIGHT", "BAG", "POKéMON", last]
    }
  rescue StandardError
    nil
  end

  def move_state(scene, idxBattler, megaEvoPossible)
    battle = scene.battle
    battler = battle.battlers[idxBattler]
    return nil unless battler
    moves = []
    battler.moves.each_with_index do |move, index|
      next unless move && move.id
      usable = true
      begin
        usable = battle.pbCanChooseMove?(idxBattler, index, false)
      rescue StandardError
        usable = true
      end
      moves << {
        "name" => text(move.name),
        "pp" => number(move.pp),
        "ppMax" => number(move.total_pp),
        "type" => text(move.type),
        "usable" => !!usable
      }
    end
    {
      "kind" => "move",
      "battler" => battler_name(scene, idxBattler),
      "mega" => !!megaEvoPossible,
      "moves" => moves
    }
  rescue StandardError
    nil
  end

  # Publishes the state and waits. Answers the command the panel chose, or nil
  # when the player went back to the top screen (then the game's own menu runs).
  def ask(state, kind)
    return nil unless state
    @waiting = state
    # The battle is published even by a game that publishes nothing else.
    SusanooHost.publish(SusanooCompanion.snapshot || { "battle" => state })
    loop do
      Graphics.update
      Input.update
      action = SusanooHost.take_action
      if action
        @waiting = nil
        return interpret(action, kind, state)
      end
      # The top screen is still the player's: any key or button ends the takeover
      # for this decision.
      if pressed_any_key?
        @waiting = nil
        return nil
      end
    end
  rescue StandardError
    @waiting = nil
    nil
  ensure
    @waiting = nil
  end

  def pressed_any_key?
    return false unless defined?(Input)
    [Input::UP, Input::DOWN, Input::LEFT, Input::RIGHT, Input::USE, Input::BACK].any? { |key| Input.trigger?(key) }
  rescue StandardError
    false
  end

  # What the panel is being asked right now, or nil when it is not the panel's turn.
  def current
    @waiting
  rescue StandardError
    nil
  end

  # "command:2" / "move:1"; a value the game's menu could have produced, or nil.
  def interpret(action, kind, state)
    name, index = action.split(":", 2)
    value = number(index)
    return nil unless value
    return nil if name != kind.to_s
    if kind == :command
      count = (state["commands"] || []).length
      value = -1 if value == 3 && state["commands"] && state["commands"].last == "CANCEL"
      return nil if value >= count && value != -1
      value
    else
      return -1 if value == -1 # back to the command menu
      return -2 if value == -2 # toggle mega evolution
      count = (state["moves"] || []).length
      return nil if value >= count
      value
    end
  rescue StandardError
    nil
  end
end

# The hook: after the game's own frame work, a snapshot a few times a second.
# Installed once per VM; a Reset re-evaluates this file and must not stack.
if defined?(Graphics) && Graphics.respond_to?(:update)
  class << Graphics
    unless method_defined?(:susanoo_update_without_companion)
      alias_method :susanoo_update_without_companion, :update
      # Graphics.update takes what the engine's own took (none in RGSS1, and
      # the engine ignores what it is given): the wrapper passes it on, so a
      # script that calls it with an argument behaves as before the companion.
      def update(*args)
        susanoo_update_without_companion(*args)
        SusanooCompanion.tick
      end
    end
  end
end
