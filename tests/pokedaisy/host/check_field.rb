# Checks the fixture's own field routines (scripts/field_actions.rb) and the field state they act on, without the engine
# and without the preload: the stubs and the routines loaded, each one called, its marker and the state it changed read
# back.
#
#   ruby check_field.rb TESTS_POKEDAISY_DIR
#
# The host run (host/run.rb + host/channel_stub.rb) sees these routines only through the preload's request tick and their
# markers; this check says what they changed and which state each one needs (the party's HP, the bag's repel, the bike,
# the dark map, the water in front). Exit 0 when every check passes.
require_relative "rgss_mock"

here = ARGV[0]
abort "usage: check_field.rb TESTS_DIR" unless here

# The game's markers, kept instead of printed (the checks read them back).
$captured = []
System.singleton_class.class_eval do
  alias_method :__rgss_puts, :puts
  define_method(:puts) { |text| $captured << text }
end

def marker(text)
  $captured.include?(text) || $captured.any? { |line| line.start_with?(text) }
end

load File.join(here, "scripts", "essentials_stubs.rb")
load File.join(here, "scripts", "field_actions.rb")

failed = false
check = lambda do |name, ok, detail = ""|
  puts "#{ok ? 'ok  ' : 'FAIL'} #{name} #{detail}".rstrip
  failed ||= !ok
end

pip, moss = $Trainer.party
check.call("field: the party starts hurt (HEAL has something to do)", pip.hp < pip.totalhp,
           "#{pip.name} #{pip.hp}/#{pip.totalhp}")
check.call("field: a party member knows FLY and FLASH", moss.moves.map(&:id).include?(:FLY) &&
           moss.moves.map(&:id).include?(:FLASH), moss.moves.map(&:id).inspect)
check.call("field: pbCanUseHiddenMove? answers for the mon that knows the move",
           pbCanUseHiddenMove?(moss, :FLY) && !pbCanUseHiddenMove?(pip, :FLY))

# HEAL: $Trainer.heal_party (the preload's heal_code, Essentials v19's path).
$Trainer.heal_party
check.call("field: heal_party restores every member's HP", $Trainer.party.all? { |p| p.hp == p.totalhp },
           $Trainer.party.map { |p| "#{p.name} #{p.hp}/#{p.totalhp}" }.join(","))
check.call("field: heal_party logged its marker", marker("PKFIX: FIELD HEAL ok party=2 healed=2 "), $captured.last.to_s)
$captured.clear
$Trainer.heal_party
check.call("field: a second heal says nothing was wrong", marker("PKFIX: FIELD HEAL ok party=2 healed=0 "))

# REPEL: pbRepel sets the steps, pbConsumeItem takes the item (the count the preload's item_count read).
check.call("field: the bag holds one repel to start with", $PokemonBag.pbQuantity(:REPEL) == 1)
pbRepel(:REPEL, 100)
check.call("field: pbRepel sets $PokemonGlobal.repel", $PokemonGlobal.repel == 100, $PokemonGlobal.repel.to_s)
check.call("field: pbRepel logged its marker", marker("PKFIX: FIELD REPEL ok item=REPEL steps=100 bag=1"))
pbConsumeItem(:REPEL)
check.call("field: pbConsumeItem uses the repel up", $PokemonBag.pbQuantity(:REPEL).zero?,
           $PokemonBag.pbQuantity(:REPEL).to_s)
check.call("field: pbConsumeItem logged the bag", marker("PKFIX: FIELD REPEL bag item=REPEL qty=1->0"))

# BIKE: the map allows it, the mount and dismount set the flag the preload reads.
check.call("field: the fixture map allows the bike", $game_map.bike_allowed && pbCanUseBike?($game_map.map_id))
check.call("field: another map's id does not", !pbCanUseBike?($game_map.map_id + 1))
pbMountBike
check.call("field: pbMountBike sets $PokemonGlobal.bicycle", $PokemonGlobal.bicycle == true)
check.call("field: pbMountBike logged its marker", marker("PKFIX: FIELD BIKE ok state=mounted map=1"))
pbDismountBike
check.call("field: pbDismountBike clears it", $PokemonGlobal.bicycle == false &&
           marker("PKFIX: FIELD BIKE ok state=dismounted map=1"))

# FLASH: the dark map lit (and the flag toggled back, as the scene's Y does).
check.call("field: the map starts dark", $game_map.dark == true)
pbUseHiddenMove(moss, :FLASH)
check.call("field: pbUseHiddenMove(:FLASH) lights the dark map", $game_map.dark == false)
check.call("field: FLASH logged the flag it changed", marker("PKFIX: FIELD FLASH ok mon=Moss dark=true->false"))
$game_map.dark = true

# FLY: the map's own pick, then the hidden move at that destination ($PokemonTemp.flydata, as the preload leaves it).
check.call("field: pbBetterRegionMap answers a fixed destination", pbBetterRegionMap(-1, true, true) == [2, 4, 8])
check.call("field: the map's pick logged its marker", marker("PKFIX: FIELD FLY ok pick=2,4,8"))
$PokemonTemp.flydata = pbBetterRegionMap(-1, true, true)
pbUseHiddenMove(moss, :FLY)
check.call("field: pbUseHiddenMove(:FLY) flies to the picked destination",
           marker("PKFIX: FIELD FLY ok mon=Moss dest=2,4,8"))

# PC: the game's own PC routine exists (the preload looks for it, then pbTrainerPC).
check.call("field: pbPokeCenterPC exists", respond_to?(:pbPokeCenterPC, true))
pbPokeCenterPC
check.call("field: the PC logged its marker", marker("PKFIX: FIELD PC ok mode=storage party=2"))

# ROD: the water in front decides (the preload refuses with -1 when it is not there), and pbFishing takes the rod's kind.
$game_player.direction = 6 # right: the water tile (4, 6)
check.call("field: facing right is water (the rod's check passes)", $game_player.pbFacingTerrainTag.can_fish == true)
$game_player.direction = 2 # down: land
check.call("field: facing any other way is not water (the rod's check refuses)",
           $game_player.pbFacingTerrainTag.can_fish == false)
$game_player.direction = 6
check.call("field: the best rod in the bag is the super rod", $PokemonBag.pbQuantity(:SUPERROD) == 1)
pbFishing(true, 3)
check.call("field: pbFishing fishes the water in front",
           marker("PKFIX: FIELD ROD ok rod=SUPERROD kind=3 water=true"))
check.call("field: pbFishing keeps the kind it was given", $PokemonTemp.fishing == 3)

exit(failed ? 1 : 0)
