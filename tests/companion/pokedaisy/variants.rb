# Drives PokeDaisy's preload on one supported engine variant, with the game's objects stubbed, and checks what it does
# with the battle field and the menus: the real battle hook (pbStartBattle), the real menu wrappers (pbCommandMenuEx,
# pbFightMenu, pbItemMenu, ...) and the real snapshot code. Plain Ruby; no game, no device.
#
#   ruby variants.rb PRELOAD (generic|reborn|classic) FIXTURE_OUT
#
#   generic   Essentials 19+ (PokeBattle_Battle / Battle, no $cache, no PBSpecies)
#   reborn    Pokémon Reborn's old engine ($cache with pkmn / types, no GameData)
#   classic   Essentials 16/17 (PBSpecies, PokeBattle_Pokemon, PBTypes)
#
# FIXTURE_OUT receives the channel call the fight menu's snapshot made (the JSON and its typed context), as JSON; the
# Rust test (crates/susanoo-app/tests/companion_fixtures.rs) feeds it to the channel. run.sh regenerates and compares.

require "json"

preload, variant, fixture_out = ARGV
abort "usage: ruby variants.rb PRELOAD (generic|reborn|classic) FIXTURE_OUT" unless preload && %w[generic reborn classic].include?(variant) && fixture_out

$variant = variant
$calls = []
$failures = []

def check(name, ok)
  if ok
    puts "ok   #{$variant}: #{name}"
  else
    puts "FAIL #{$variant}: #{name}"
    $failures << name
  end
end

# Essentials' Graphics: a frame counter; the preload wraps update.
module Graphics
  class << self
    def frame_count = @frame_count_value ||= 0
    def frame_rate = 60

    def update(*)
      @frame_count_value = frame_count + 1
    end
  end
end

module Input
  def self.trigger?(_button) = false
end

# The channel, as channel_ruby.rs answers for the calls a preload makes (no picks here: the channel's rules are tested
# in Rust).
module SusanooCompanionChannel
  def self.protocol = 1

  def self.publish(*args)
    $calls << [:publish, *args]
    true
  end

  def self.take_action(*args)
    $calls << [:take, *args]
    nil
  end
end

# A stub game object: every method it lacks is nil, which the preload's guards turn into "not there".
class Stub
  def initialize(**attributes)
    @attributes = attributes
  end

  def method_missing(name, *_args)
    @attributes[name]
  end

  # Kernel#pp is private, so an attribute named pp needs its own reader.
  def pp = @attributes[:pp]

  def respond_to_missing?(_name, _include_private = false) = false
end

# Essentials' battle: pbStartBattle runs the block as the battle (the preload's wrapper sets the battle around it).
class PokeBattle_Battle
  attr_reader :battlers

  def initialize(battlers)
    @battlers = battlers
  end

  # The preload's battle id: what its battle hook and snapshot read as `battle.object_id`. Redefined on purpose (the
  # warning Ruby gives for it is expected).
  $VERBOSE, verbose = nil, $VERBOSE
  def object_id = 4242
  $VERBOSE = verbose

  def pbStartBattle(*_args)
    yield if block_given?
  end

  def pbSideSize(_side) = 1
  def doublebattle = true
  def pbIsWild? = false
end

# Essentials' scene: each menu runs fifteen frames (the preload publishes once in each), then returns.
class PokeBattle_Scene
  def pbUpdate(_cw = nil) = nil
  def pbFrameUpdate(_cw = nil) = nil

  def pbCommandMenuEx(_battler, *_rest)
    15.times { Graphics.update }
    :command
  end

  def pbFightMenu(_battler, *_rest)
    15.times { Graphics.update }
    :fight
  end

  def pbItemMenu(_battler, *_rest)
    15.times { Graphics.update }
    :bag
  end
end

def make_move(name, id)
  Stub.new(name: name, id: id, move: id, pp: 10, total_pp: 10, totalpp: 10, type: 0, baseDamage: 40, basedamage: 40)
end

def pokemon_stub(number)
  Stub.new(name: "Mon#{number}", species: number + 1, level: 20, hp: 30, totalhp: 40, egg?: false, gender: 0, shiny?: false)
end

def battler(index, moves, pokemon_index)
  Stub.new(
    index: index,
    pokemonIndex: pokemon_index,
    pokemon: pokemon_stub(index),
    displayPokemon: nil,
    level: 20, hp: 30, totalhp: 40, status: nil, fainted?: false, isFainted?: false,
    moves: moves.each_with_index.map { |id, n| make_move("Move#{n}", id + 1) },
    stages: {}, attack: 1, defense: 1, speed: 1, spatk: 1, spdef: 1,
    item: nil, ability: nil, type1: 0, type2: 0
  )
end

# Variant set-up, before the preload loads.
case variant
when "reborn"
  class ConstCache
    def pkmn = {}
    def types = {}
    def moves = {}
    def items = {}
    def abil = {}
    def natures = {}
    def mapdata = {}
    def town_map = {}
  end
  $cache = ConstCache.new
when "classic"
  Object.const_set(:PBSpecies, Module.new)
  Object.const_set(:PBTypes, Module.new)
  Object.const_set(:PokeBattle_Pokemon, Class.new)
end

# The player's trainer, with a party of three (a battle always has one).
$Trainer = Stub.new(name: "Red", money: 3000, party: [pokemon_stub(0), pokemon_stub(1), pokemon_stub(2)])

load preload

# The hooks are installed on the first frames, as the game's first updates: warm up before the first menu.
2.times { Graphics.update }

# Battler 0 (player, four moves), battler 1 (foe), battler 2 (player, two moves): a doubles battle.
battlers = [battler(0, [1, 2, 3, 4], 0), battler(1, [5], 0), battler(2, [6, 7], 1)]
battle = PokeBattle_Battle.new(battlers)
scene = PokeBattle_Scene.new
battle.pbStartBattle do
  scene.pbCommandMenuEx(0)  # entry 1: command, battler 0
  scene.pbCommandMenuEx(2)  # entry 2: command, battler 2 (another battler, the same menu)
  scene.pbFightMenu(2)      # entry 3: fight, battler 2
  scene.pbItemMenu(2)       # entry 4: bag (no battler named: it keeps battler 2)
end
2.times { Graphics.update }

publishes = $calls.select { |c| c[0] == :publish }
takes = $calls.select { |c| c[0] == :take }

check "the channel is called with seven typed arguments", publishes.all? { |c| c.size == 8 }
check "every pick is asked with five typed arguments", takes.all? { |c| c.size == 6 }
check "the battle's id is the preload's (battle.object_id)", publishes.all? { |c| c[4] == 4242 || c[4].nil? }

def entries(publishes)
  publishes.map { |c| [c[5], c[6], c[7]] }.uniq
end

seen = entries(publishes)
check "the first command entry is published as command, battler 0, entry 1", seen.include?(["command", 0, 1])
check "the second command entry (another battler) is entry 2, battler 2", seen.include?(["command", 2, 2])
check "the fight entry is entry 3, battler 2", seen.include?(["fight", 2, 3])
check "the bag entry keeps battler 2 and is entry 4", seen.include?(["bag", 2, 4])
check "entries count up, never reused", seen.map { |_, _, id| id }.sort == seen.map { |_, _, id| id }.sort.uniq

# The battle field the snapshot carries, for the menu it was published in.
battle_fields = publishes.map { |c| JSON.parse(c[1])["battle"] }.compact
check "the battle field names the menu and the battler the channel was told", publishes.all? { |c|
  b = JSON.parse(c[1])["battle"]
  b.nil? || (b["menu"] == c[5] && b["menuBattler"] == c[6])
}
check "the battle field lists the player's battlers with their index and moves", battle_fields.all? { |b|
  b["player"].is_a?(Array) && b["player"].all? { |p| p.key?("index") && p["moves"].is_a?(Array) }
}
check "the active battler's moves are counted as the battle has them", battle_fields.any? { |b|
  b["player"].find { |p| p["index"] == 2 }&.fetch("moves")&.length == 2
}
check "the battle field has the foes too", battle_fields.any? { |b| b["foes"].is_a?(Array) }

# The fight menu's snapshot, as the fixture: the JSON and the typed context it was published with.
fight = publishes.find { |c| c[5] == "fight" && c[6] == 2 }
check "a snapshot was published in the fight menu", !fight.nil?
if fight
  json = fight[1]
  fixture = {
    "variant" => variant,
    "publish" => {
      "json" => json,
      "protocol" => fight[2],
      "frame" => fight[3],
      "battle_id" => fight[4],
      "menu" => fight[5],
      "menu_battler" => fight[6],
      "menu_id" => fight[7],
    },
    "expect" => {
      "moves" => JSON.parse(json)["battle"]["player"].find { |p| p["index"] == 2 }["moves"].length,
      "party" => (JSON.parse(json)["party"] || []).length,
    },
  }
  File.write(fixture_out, JSON.pretty_generate(fixture) + "\n")
end

exit(1) unless $failures.empty?
puts "all checks passed (#{$variant})"
