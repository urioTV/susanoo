# The game's own field routines that PokeDaisy's companion preload (linux/pc_games/pokedaisy_companion.rb) calls for its
# field actions: HEAL, PC, FLY, FLASH, REPEL, BIKE and ROD. On a real early game only the refusals are seen (no party move,
# no repel in the bag, no map flag), so the fixture stands in for the routines a late game has, minimally: each one does
# what the companion's check expects, changes the fixture's state where it is cheap, and logs the marker the checks read.
#
#   PKFIX: FIELD HEAL ok ...             $Trainer.heal_party (the whole party: HP restored, status gone)
#   PKFIX: FIELD PC ok ...               pbPokeCenterPC (the PC's screen; here only its marker)
#   PKFIX: FIELD FLY ok pick=...         pbBetterRegionMap (the region map's pick: a fixed destination, no screen)
#   PKFIX: FIELD FLY ok mon=...          pbUseHiddenMove(p, :FLY) (the hidden move used, at the picked destination)
#   PKFIX: FIELD FLASH ok ...            pbUseHiddenMove(p, :FLASH) (the dark map lit: $game_map.dark goes off)
#   PKFIX: FIELD REPEL ok ...            pbRepel (the repel's steps set on $PokemonGlobal)
#   PKFIX: FIELD REPEL bag ...           pbConsumeItem (the one used up, as the item's own use does)
#   PKFIX: FIELD BIKE ok state=...       pbMountBike / pbDismountBike ($PokemonGlobal.bicycle)
#   PKFIX: FIELD ROD ok ...              pbFishing (the water in front: the facing terrain's can_fish)
#
# The routines that only answer a question (pbQuantity, pbCanUseBike?, pbCanUseHiddenMove?) log nothing: they run in the
# request's check, before the preload's answer, and an action's marker means the whole path ran (answered 0, then opened).
# Every function is a top-level method, as the games define them: the preload calls them with an implicit receiver on its
# own module, which sees Object's private methods, and asks for them with respond_to?(:name, true).
#
# The dark map's flag is toggleable from the scene (key L, the pad's L1), so FLASH can be used again after it
# lit the map.
module FixtureField
  # The destination FLY's own map pick gives, without the blocking map screen: [map id, x, y], as $PokemonTemp.flydata.
  FLY_PICK = [2, 4, 8].freeze
  # The rods the companion's ROD looks for in the bag, and the fishing kind the games use for each (1 old, 2 good, 3 super).
  RODS = { OLDROD: 1, GOODROD: 2, SUPERROD: 3 }.freeze

  module_function

  # One marker of a field action: every line the checks read starts with PKFIX:.
  def mark(text)
    System.puts("PKFIX: FIELD #{text}")
  end

  # The party as "Name hp/totalhp, ...", for the markers that change it.
  def party
    $Trainer.party.map { |p| "#{p.name} #{p.hp}/#{p.totalhp}" }.join(",")
  end

  def wounded
    $Trainer.party.count { |p| p.hp < p.totalhp || !p.status.nil? }
  end
end

# HEAL: the party healed (Essentials' own $Trainer.heal_party; v20+ calls it on $player, which this game doesn't have).
class PokemonTrainer
  def heal_party
    before = FixtureField.wounded
    @party.each do |p|
      p.hp = p.totalhp
      p.status = nil
    end
    FixtureField.mark("HEAL ok party=#{@party.length} healed=#{before} hp=#{FixtureField.party}")
    true
  end
end

# PC: the PC's screen. A blocking scene in the games; the fixture only says it opened (the preload answers the request
# first, so nothing is left waiting on it).
def pbPokeCenterPC
  FixtureField.mark("PC ok mode=storage party=#{$Trainer.party.length}")
  true
end

# PC's older name, so a game with the v19 one is a path too (the preload looks for either).
def pbTrainerPC
  FixtureField.mark("PC ok mode=trainer party=#{$Trainer.party.length}")
  true
end

# FLY's own entry point (it only has to exist: the picker below is what the companion calls).
def pbFly
  true
end

# FLY: the region map's picker. The games open a blocking map screen; the fixture answers with a fixed destination, which
# the preload puts in $PokemonTemp.flydata for pbUseHiddenMove (whose marker says which one it found).
def pbBetterRegionMap(_map = -1, _can_cancel = true, _use_fly_data = true)
  FixtureField.mark("FLY ok pick=#{FixtureField::FLY_PICK.join(',')}")
  FixtureField::FLY_PICK
end

# FLY and FLASH: Essentials' hidden move use. FLASH lights a dark map; FLY goes to the destination the map picked.
def pbUseHiddenMove(pokemon, move)
  mon = pokemon.respond_to?(:name) ? pokemon.name : "none"
  case move.to_s
  when "FLY"
    dest = $PokemonTemp.flydata
    FixtureField.mark("FLY ok mon=#{mon} dest=#{dest.is_a?(Array) ? dest.join(',') : 'none'}")
  when "FLASH"
    before = $game_map.dark ? "true" : "false"
    $game_map.dark = false
    FixtureField.mark("FLASH ok mon=#{mon} dark=#{before}->#{$game_map.dark}")
  else
    System.puts("PKFIX: INFO FIELD hidden move=#{move} mon=#{mon} (not a field move here)")
  end
  true
end

# Whether the party's mon may use the hidden move here (the companion's check; the games also judge badges, the map and
# the move's own handler). The fixture allows it: the mon offered is the one that knows the move.
def pbCanUseHiddenMove?(pokemon, move, _show_message = true)
  pokemon.respond_to?(:moves) && pokemon.moves.any? { |m| m.id == move }
end

# REPEL: the game's own routine (Essentials sets $PokemonGlobal.repel to the item's steps; the companion checks the bag and
# that no repel is running before it asks). pbConsumeItem uses the one up, as the item's own use does.
def pbRepel(item, steps)
  $PokemonGlobal.repel = steps.to_i
  FixtureField.mark("REPEL ok item=#{item} steps=#{$PokemonGlobal.repel} bag=#{$PokemonBag.pbQuantity(item)}")
  true
end

def pbConsumeItem(item, quantity = 1)
  before = $PokemonBag.pbQuantity(item)
  $PokemonBag.pbDeleteItem(item, quantity)
  FixtureField.mark("REPEL bag item=#{item} qty=#{before}->#{$PokemonBag.pbQuantity(item)}")
  true
end

# BIKE: the game's own mount and dismount (the key item's use). The map allows the bike (FixtureMap#bike_allowed).
def pbCanUseBike?(map_id = nil)
  return false unless $game_map
  return false if map_id && map_id != $game_map.map_id
  $game_map.bike_allowed
end

def pbMountBike
  $PokemonGlobal.bicycle = true
  FixtureField.mark("BIKE ok state=mounted map=#{$game_map.map_id}")
  true
end

def pbDismountBike
  $PokemonGlobal.bicycle = false
  FixtureField.mark("BIKE ok state=dismounted map=#{$game_map.map_id}")
  true
end

# ROD: the fishing scene (the companion answers 0 before it opens). The best rod in the bag decides the kind, and the
# water in front of the player is what the rod's own check reads.
def pbFishing(_has_encounter = true, rod_kind = 1)
  rod = FixtureField::RODS.key(rod_kind.to_i) || :OLDROD
  water = $game_player.pbFacingTerrainTag.can_fish
  $PokemonTemp.fishing = rod_kind.to_i
  FixtureField.mark("ROD ok rod=#{rod} kind=#{rod_kind} water=#{water} bite=fixture")
  true
end
