# Essentials-shaped stubs for the PokeDaisy fixture. Only what PokeDaisy's companion preload
# (linux/pc_games/pokedaisy_companion.rb, its Essentials v19 path) reads: GameData (defined, so the
# Reborn and Classic readers stay off), $Trainer with a party, $PokemonBag with pockets, $game_map,
# $game_player, $game_temp and $game_system, the field globals ($PokemonGlobal, $PokemonTemp), and
# PokeBattle_Battle / PokeBattle_Scene for the battle hook. Everything here is invented: species,
# items, moves and names are the fixture's own.
#
# The field state a companion field action needs is here too (a party move, a repel, a bike, a rod, a
# dark map, a water tile, a bike-allowed map); the game's own routines they call are in
# scripts/field_actions.rb.

module GameData
  class Type
    TABLE = {}
    attr_reader :id, :id_number, :name, :weaknesses, :resistances, :immunities

    def initialize(id, number, name, weaknesses, resistances, immunities)
      @id = id
      @id_number = number
      @name = name
      @weaknesses = weaknesses
      @resistances = resistances
      @immunities = immunities
    end

    def pseudo_type
      false
    end

    def self.get(id)
      TABLE[id.to_sym] || raise("unknown type #{id}")
    end

    def self.each(&block)
      TABLE.each_value(&block)
    end
  end

  class Species
    TABLE = {}
    attr_reader :id, :id_number, :name, :types

    def initialize(id, number, name, types)
      @id = id
      @id_number = number
      @name = name
      @types = types
    end

    def self.get(id)
      TABLE[id.to_sym] || raise("unknown species #{id}")
    end

    def self.icon_filename(_species, _form = 0)
      "Graphics/Icons/pkfix_mon"
    end

    def self.icon_filename_from_pokemon(pokemon)
      icon_filename(pokemon.species, pokemon.form)
    end
  end

  class Item
    TABLE = {}
    attr_reader :id, :name, :description

    def initialize(id, name, description)
      @id = id
      @name = name
      @description = description
    end

    def self.get(id)
      TABLE[id.to_sym] || raise("unknown item #{id}")
    end

    def self.icon_filename(_id)
      "Graphics/Icons/pkfix_mon"
    end
  end

  class Move
    TABLE = {}
    attr_reader :id, :name, :type, :base_damage

    def initialize(id, name, type, base_damage)
      @id = id
      @name = name
      @type = type
      @base_damage = base_damage
    end

    def self.get(id)
      TABLE[id.to_sym] || raise("unknown move #{id}")
    end
  end

  class Nature
    attr_reader :id, :id_number, :name

    def initialize(id, number, name)
      @id = id
      @id_number = number
      @name = name
    end
  end

  class Ability
    TABLE = {}
    attr_reader :id, :name

    def initialize(id, name)
      @id = id
      @name = name
    end

    def self.get(id)
      TABLE[id.to_sym] || raise("unknown ability #{id}")
    end
  end

  [
    Type.new(:NORMAL, 0, "Plain", [], [], []),
    Type.new(:FIRE, 1, "Ember", [:WATER], [:FIRE], []),
    Type.new(:WATER, 2, "Splash", [], [:FIRE], []),
  ].each { |t| Type::TABLE[t.id] = t }

  [
    Species.new(:PEBBLET, 1, "Pebblet", [:NORMAL]),
    Species.new(:MOSSLING, 2, "Mossling", [:WATER]),
  ].each { |s| Species::TABLE[s.id] = s }

  [
    Item.new(:PKFIXPOTION, "Tonic", "Restores a little HP. Invented for the fixture."),
    Item.new(:PKFIXBALL, "Snare Ball", "Catches a wild fixture creature."),
    Item.new(:PKFIXMED, "Salve", "A fixture medicine."),
    Item.new(:PKFIXKEY, "Fixture Key", "Opens nothing."),
    # The items the companion's field actions need in the bag: REPEL, BIKE and ROD.
    Item.new(:REPEL, "Ward Spray", "Keeps the weak away for a while. Invented for the fixture."),
    Item.new(:BICYCLE, "Fixture Bike", "Rides faster where the map allows it. Invented for the fixture."),
    Item.new(:SUPERROD, "Long Rod", "Fishes from the water in front. Invented for the fixture."),
  ].each { |i| Item::TABLE[i.id] = i }

  [
    Move.new(:PKFIXTACKLE, "Nudge", :NORMAL, 40),
    Move.new(:PKFIXSPLASH, "Splash Pat", :WATER, 60),
    Move.new(:PKFIXEMBER, "Ember Dot", :FIRE, 55),
    Move.new(:PKFIXGROW, "Grow Moss", :NORMAL, 0),
    # The field (hidden) moves the companion's FLY and FLASH look for in the party. No damage: they are used on the map.
    Move.new(:FLY, "Sky Hop", :NORMAL, 0),
    Move.new(:FLASH, "Glow Lamp", :NORMAL, 0),
  ].each { |m| Move::TABLE[m.id] = m }

  NATURE = Nature.new(:HARDY, 0, "Steady")
  ABILITY = Ability.new(:PKFIXABIL, "Pebble Guard")
  Ability::TABLE[ABILITY.id] = ABILITY
end

class PokemonMove
  attr_reader :id, :name, :pp, :total_pp, :type

  def initialize(id, pp)
    data = GameData::Move.get(id)
    @id = id
    @name = data.name
    @pp = pp
    @total_pp = 20
    @type = data.type
  end

  def baseDamage
    GameData::Move.get(@id).base_damage
  end
end

# A party member: Essentials' Pokemon, the methods the companion calls. Stats are fixed numbers.
class Pokemon
  attr_accessor :species, :form, :level, :hp, :status, :gender, :item, :name, :shiny
  attr_reader :moves, :iv, :ev, :nature, :ability

  def initialize(species, level, name, hp, moves)
    @species = species
    @form = 0
    @level = level
    @name = name
    @totalhp = 40 + level
    @hp = hp
    @status = nil
    @gender = 0
    @shiny = false
    @item = nil
    @nature = GameData::NATURE
    @ability = GameData::ABILITY
    @moves = moves.map { |id| PokemonMove.new(id, 20) }
    @iv = { HP: 31, ATTACK: 30, DEFENSE: 29, SPECIAL_ATTACK: 28, SPECIAL_DEFENSE: 27, SPEED: 26 }
    @ev = { HP: 4, ATTACK: 0, DEFENSE: 0, SPECIAL_ATTACK: 0, SPECIAL_DEFENSE: 0, SPEED: 252 }
  end

  def totalhp; @totalhp; end
  def attack; 10 + @level; end
  def defense; 9 + @level; end
  def spatk; 11 + @level; end
  def spdef; 8 + @level; end
  def speed; 12 + @level; end
  def speciesName; GameData::Species.get(@species).name; end
  def species_data; GameData::Species.get(@species); end
  def type1; GameData::Species.get(@species).types[0]; end
  def type2; nil; end
  def egg?; false; end
  def shiny?; @shiny; end
  def isFusion?; false; end
end

class PokemonTrainer
  attr_accessor :name, :money, :party
  attr_reader :public_ID, :trainer_type, :badges

  def initialize(name, public_id)
    @name = name
    @public_ID = public_id
    @money = 0
    @badges = 2
    @trainer_type = :PKFIXTRAINER
    @party = []
  end

  def badge_count
    @badges
  end
end

class PokemonBag
  attr_accessor :pockets

  def self.pocketNames
    ["", "Items", "Medicine", "Key Items"]
  end

  # The bag the companion's field actions read: a repel in Items, the bike and the rod in Key Items, as the games keep
  # them. Pockets are [[id, quantity], ...] from the second on (the first is the names' slot, as in Essentials).
  def initialize
    @pockets = [[], [[:PKFIXPOTION, 3], [:PKFIXBALL, 5], [:REPEL, 1]], [[:PKFIXMED, 1]],
                [[:PKFIXKEY, 1], [:BICYCLE, 1], [:SUPERROD, 1]]]
  end

  # How many of [item] the bag holds, over every pocket (Essentials' own name: the companion's item_count finds it).
  def pbQuantity(item)
    n = 0
    @pockets.each { |pocket| pocket.each { |id, qty| n += qty.to_i if id == item } }
    n
  end

  # Takes [qty] out of the pocket that holds it, dropping the entry when it runs out. True when it took any.
  def pbDeleteItem(item, qty = 1)
    @pockets.each do |pocket|
      pair = pocket.find { |id, _| id == item }
      next unless pair
      pair[1] -= qty
      pocket.delete(pair) if pair[1].to_i <= 0
      return true
    end
    false
  end
end

# What the map and the field read: one map (id 1), the player's tile, no event running. Two map flags the
# companion's field actions ask for: the map is dark (FLASH lights it) and allows the bike (BIKE needs it).
class FixtureMap
  WATER = [[4, 6]].freeze # the water tiles: (4, 6) is the one the player starts out facing

  attr_reader :map_id, :width, :height
  attr_accessor :dark, :bike_allowed

  def initialize
    @map_id = 1
    @width = 20
    @height = 15
    @dark = true          # a cave-like map: lit by FLASH (key L in the scene toggles the flag back)
    @bike_allowed = true  # pbCanUseBike? answers from here
  end

  def water?(x, y)
    WATER.include?([x, y])
  end
end

# The player's tile and the way it looks: the rod (ROD) fishes what is in front, so the facing decides.
class FixturePlayer
  # RGSS's directions: 2 down, 4 left, 6 right, 8 up.
  STEPS = { 2 => [0, 1], 4 => [-1, 0], 6 => [1, 0], 8 => [0, -1] }.freeze

  attr_accessor :x, :y, :direction, :move_route_forcing

  def initialize
    @x = 3
    @y = 6
    @direction = 6 # facing right, at the water tile (4, 6): the rod has water from the start
    @move_route_forcing = false
  end

  # The terrain in front of the player (Essentials' own name; the companion's ROD reads can_fish from it).
  def pbFacingTerrainTag
    dx, dy = STEPS.fetch(@direction, [0, 1])
    FixtureTerrainTag.at($game_map, @x + dx, @y + dy)
  end
end

# A terrain tag as the games' data has it: only the one field the companion's rod reads.
class FixtureTerrainTag
  attr_reader :id, :can_fish

  def initialize(id, can_fish)
    @id = id
    @can_fish = can_fish
  end

  def self.at(map, x, y)
    map.respond_to?(:water?) && map.water?(x, y) ? WATER : LAND
  end

  WATER = new(:Water, true)
  LAND = new(:Land, false)
end

# Essentials' global field state: the repel's steps left and the bike, which the companion's REPEL and BIKE read
# (and the field routines set).
class FixtureGlobal
  attr_accessor :repel, :bicycle

  def initialize
    @repel = 0
    @bicycle = false
  end
end

# Essentials' per-map temp data: FLY's destination, as the games' fly screen leaves it for the hidden move to use.
class FixtureMapTemp
  attr_accessor :flydata, :fishing
end

class FixtureTemp
  attr_accessor :in_battle, :menu_calling, :in_menu, :message_window_showing,
                :transition_processing, :player_transferring

  def initialize
    @in_battle = false
    @menu_calling = false
    @in_menu = false
    @message_window_showing = false
    @transition_processing = false
    @player_transferring = false
  end
end

class FixtureInterpreter
  def running?
    false
  end
end

class FixtureSystem
  def map_interpreter
    @map_interpreter ||= FixtureInterpreter.new
  end
end

def pbMapInterpreterRunning?
  false
end

def pbGetMapNameFromId(_id)
  "Fixture Field"
end

$Trainer = PokemonTrainer.new("FIXTURE", 4242)
$Trainer.money = 1000
# Pip is hurt (30 of 52), so a HEAL shows its effect. Moss knows the two field moves, so FLY and FLASH have a carrier.
$Trainer.party = [
  Pokemon.new(:PEBBLET, 12, "Pip", 30, [:PKFIXTACKLE, :PKFIXGROW]),
  Pokemon.new(:MOSSLING, 9, "Moss", 28, [:PKFIXSPLASH, :PKFIXEMBER, :FLY, :FLASH]),
]
$PokemonBag = PokemonBag.new
$PokemonGlobal = FixtureGlobal.new
$PokemonTemp = FixtureMapTemp.new
$game_map = FixtureMap.new
$game_player = FixturePlayer.new
$game_temp = FixtureTemp.new
$game_system = FixtureSystem.new

# ---- the battle (Essentials v19 names) ------------------------------------------------------------------------------
class PokeBattle_Battler
  attr_reader :index, :pokemon, :pokemonIndex, :stages

  def initialize(index, pokemon, pokemon_index)
    @index = index
    @pokemon = pokemon
    @pokemonIndex = pokemon_index
    @stages = { ATTACK: 0, DEFENSE: 0, SPEED: 0, SPECIAL_ATTACK: 0, SPECIAL_DEFENSE: 0, ACCURACY: 0, EVASION: 0 }
  end

  def displayPokemon; @pokemon; end
  def level; @pokemon.level; end
  def hp; @pokemon.hp; end
  def totalhp; @pokemon.totalhp; end
  def status; @pokemon.status; end
  def item; @pokemon.item; end
  def ability; @pokemon.ability.id; end
  def moves; @pokemon.moves; end
  def attack; @pokemon.attack; end
  def defense; @pokemon.defense; end
  def speed; @pokemon.speed; end
  def spatk; @pokemon.spatk; end
  def spdef; @pokemon.spdef; end
  def fainted?; @pokemon.hp <= 0; end
  def pbTypes(_with_type3 = false); [@pokemon.type1]; end
end

# A tiny battle: one turn. Command (FIGHT, BAG, POKEMON, RUN), then a move when FIGHT. The companion's battle hook
# wraps pbStartBattle and the menus (pbUpdate, pbCommandMenuEx, pbFightMenu).
class PokeBattle_Battle
  attr_reader :battlers, :scene

  def initialize(battlers, trainer = false)
    @battlers = battlers
    @trainer = trainer
    @scene = PokeBattle_Scene.new(self)
  end

  def trainerBattle?; @trainer; end
  def pbSideSize(_side); 1; end
  def pbParty(_side); $Trainer.party; end

  def pbStartBattle
    $game_temp.in_battle = true
    choice = @scene.pbCommandMenuEx(0)
    System.puts("PKFIX: BATTLE turn command=#{choice.inspect} move=#{@scene.move.inspect}")
    System.puts("PKFIX: BATTLE pick_path=#{@scene.pick_path}")
    choice
  ensure
    $game_temp.in_battle = false
  end
end

class PokeBattle_MenuWindow
  attr_accessor :index, :confirmed, :cancelled
  attr_reader :names

  def initialize(names)
    @names = names
    @index = 0
    @confirmed = false
    @cancelled = false
  end

  def count; @names.length; end
end

class PokeBattle_Scene
  MENU_FRAMES = 1200 # 20 s at 60 fps: a menu nobody answers gives up, as the battle would wait
  COMMANDS = ["FIGHT", "BAG", "POKEMON", "RUN"].freeze
  FIGHT = 0

  attr_reader :sprites, :move, :pick_path

  def initialize(battle)
    @battle = battle
    @sprites = {}
    @move = nil
    @pick_path = :input # the companion's picks take over when one is used (FixturePicks)
  end

  # The command stage, then the fight stage when FIGHT is picked; a BACK in the fight stage opens the command menu
  # again, as the game's own would. Both stages take the companion's picks (FixturePicks) and the keys.
  def pbCommandMenuEx(idxBattler = 0)
    @move = nil
    tries = 0
    while tries < 4
      tries += 1
      FixturePicks.enter(:command, idxBattler)
      win = open_window("commandWindow", COMMANDS)
      answer = run_menu(win, :command)
      close_window("commandWindow")
      return nil unless answer # a timeout, or a BACK at the command window: no command this turn
      command = answer[1]
      return command unless command == FIGHT
      @move = pbFightMenu(idxBattler)
      return FIGHT unless @move.nil? # a move was picked; a BACK (or a timeout) opens the command menu again
    end
    nil
  end

  def pbFightMenu(idxBattler = 0)
    battler = @battle.battlers.select { |b| b.index.even? }.first || @battle.battlers.first
    FixturePicks.enter(:fight, idxBattler)
    win = open_window("fightWindow", battler.moves.map(&:name))
    answer = run_menu(win, :fight)
    close_window("fightWindow")
    return nil unless answer && answer[0] == :fight
    index = answer[1]
    return index if index < battler.moves.length
    System.puts("PKFIX: INFO pick ignored kind=fight index=#{index.inspect} menu=fight: no such move")
    nil
  end

  def open_window(key, names)
    win = PokeBattle_MenuWindow.new(names)
    @sprites[key] = win
    win
  end

  def close_window(key)
    @sprites.delete(key)
  end

  # One frame of the menu: the cursor and the answers. The keys, when no pick answers this frame.
  def pbUpdate(cw = nil)
    return unless cw
    cw.index = (cw.index - 1) % cw.count if Input.trigger?(Input::LEFT) || Input.trigger?(Input::UP)
    cw.index = (cw.index + 1) % cw.count if Input.trigger?(Input::RIGHT) || Input.trigger?(Input::DOWN)
    cw.confirmed = true if Input.trigger?(Input::C)
    cw.cancelled = true if Input.trigger?(Input::B)
  end

  # One window's frames: the companion's pick first, then the keys. Returns [kind, index] ([kind] :action at the command
  # stage, :fight in the fight stage), [:back], or nil when the window timed out.
  def run_menu(win, stage)
    MENU_FRAMES.times do
      Graphics.update # the engine frame: the preload publishes here and takes a pick into its own hand
      Input.update
      pick = FixturePicks.take
      answer = pick ? FixturePicks.answer(stage, pick) : nil
      if answer
        return answer if answer[0] == :back
        @pick_path = :channel
        win.index = answer[1]
        win.confirmed = true
        return answer
      end
      next if pick # a pick for the other window: dropped, and the keys get no say in the same frame
      pbUpdate(win)
      return [stage == :command ? :action : :fight, win.index] if win.confirmed
      return [:back] if win.cancelled
    end
    nil
  end
end

# ---- the game's own save (Essentials v20+ has `Game.save`) -----------------------------------------------------------
# A companion "SAVE NOW" request is answered by the game's own routine, so an Essentials-like game has one. The fixture's
# is one writer for the file the A key already wrote: [FixtureSave] is the code path both use, and the scene's field state
# is what it saves (the scene is `$scene`, as in a real game).
module FixtureSave
  SUBDIR = "pkfix"
  FILE = "save.rxdata"

  module_function

  # The save file, in Susanoo's data directory (never in the game's folder), with its folder made if it is missing.
  def path
    dir = File.join(System.data_directory, SUBDIR)
    Dir.mkdir(dir) unless File.directory?(dir)
    File.join(dir, FILE)
  end

  # Writes one state and returns the bytes, so a caller can compare them with the file.
  def write(state)
    bytes = Marshal.dump(state)
    File.open(path, "wb") { |f| f.write(bytes) }
    bytes
  end

  def read
    Marshal.load(File.open(path, "rb") { |f| f.read })
  end
end

module Game
  module_function

  # Essentials v20 and up save with `Game.save`; the preload's request calls it and gives its result as the answer (0 OK
  # for true, -3 FAILED for anything else). Off the field there is no scene to read, so it refuses instead of writing a
  # half state; a raise is logged and answered the same way.
  def save
    scene = $scene
    unless defined?(Scene_Map) && scene.is_a?(Scene_Map) && scene.respond_to?(:state)
      System.puts("PKFIX: SAVE request failed: not on the field")
      return false
    end
    bytes = FixtureSave.write(scene.state)
    System.puts("PKFIX: SAVE request ok bytes=#{bytes.bytesize}")
    true
  rescue Exception => e
    System.puts("PKFIX: SAVE request failed #{e.class}: #{e.message}")
    false
  end
end
