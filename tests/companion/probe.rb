# An Essentials-shaped probe: the objects Susanoo's companion reads, and a loop.
# Nothing here is a game; it exists so the companion channel can be checked on a
# device without a real Pokémon game.
class ProbeMon
  attr_reader :name, :level, :hp, :totalhp, :status

  def initialize(name, level, hp, totalhp, status = nil)
    @name = name
    @level = level
    @hp = hp
    @totalhp = totalhp
    @status = status
  end

  def item; nil; end
  def egg?; false; end
  def gender; 0; end
end

class ProbeDex
  def seen_count; 42; end
  def owned_count; 17; end
end

class ProbeTrainer
  attr_accessor :party, :money, :name

  def pokedex; @pokedex ||= ProbeDex.new; end
  def badge_count; 3; end
end

class ProbeBag
  def pockets
    [[[:POTION, 5], [:ANTIDOTE, 1]], [[:SUPER_POTION, 2]], [], [], [], [], [], [[:BICYCLE, 1]]]
  end
end

class ProbeItemData
  def initialize(name) = @name = name
  def name = @name

  def self.get(id)
    new({ POTION: "POTION", ANTIDOTE: "ANTIDOTE", SUPER_POTION: "SUPER POTION", BICYCLE: "BICYCLE" }[id] || id.to_s)
  end
end
module GameData
  Item = ProbeItemData
end

class ProbeMap
  def name; "PALLET TOWN"; end
  def map_id; 1; end
end

# A stand-in for the game's own icon sprite: a two-frame sheet of flat colours.
class ProbeIconSprite
  attr_reader :bitmap, :src_rect

  def initialize(_pokemon, _viewport = nil)
    @bitmap = Bitmap.new(128, 64)
    @bitmap.fill_rect(0, 0, 64, 64, Color.new(200, 40, 40))
    @bitmap.fill_rect(64, 0, 64, 64, Color.new(40, 80, 200))
    @src_rect = Rect.new(0, 0, 64, 64)
  end

  def dispose
    @bitmap.dispose if @bitmap
    @bitmap = nil
  end
end
PokemonIconSprite = ProbeIconSprite

$Trainer = ProbeTrainer.new
$Trainer.name = "PROBE"
$Trainer.money = 12_345
$Trainer.party = [ProbeMon.new("PIKACHU", 12, 30, 45), ProbeMon.new("ODDISH", 9, 0, 28, :PSN)]
$PokemonBag = ProbeBag.new
$game_map = ProbeMap.new

System.puts("SANITY: OK companion probe ready")

loop do
  Graphics.update
  Input.update
  break if Input.trigger?(Input::B)
end
