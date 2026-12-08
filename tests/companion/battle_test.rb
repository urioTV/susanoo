# The battle takeover, checked without a game: a fake `Scene_Battle` whose two
# menus are wrapped by `SusanooBattle::Commands` exactly as they are in a real
# battle, and a fake host that answers with a scripted choice.
#
# Run with the devshell's Ruby: tests/companion/run.sh

require_relative "../../crates/susanoo-app/src/companion.rb"

$failures = 0

def check(name)
  ok = yield
  if ok
    puts "ok: #{name}"
  else
    $failures += 1
    puts "FAIL: #{name}"
  end
rescue StandardError => e
  $failures += 1
  puts "FAIL: #{name} (#{e.class}: #{e.message})"
end

# --- the host the script talks to -------------------------------------------

module SusanooHost
  class << self
    attr_accessor :published, :actions

    def publish(hash)
      self.published = hash
    end

    def take_action
      (actions || []).shift
    end
  end
end

# The engine's frame calls: no picture, no input, but the loop must run.
module Graphics
  def self.update; end

  def self.frame_count
    @frames = (@frames || 0) + 1
  end
end

module Input
  UP = :up
  DOWN = :down
  LEFT = :left
  RIGHT = :right
  USE = :use
  BACK = :back

  class << self
    def update; end

    def trigger?(_key)
      false
    end
  end
end

# --- the game's battle, as little of it as the menus touch -------------------

FakeMove = Struct.new(:id, :name, :pp, :total_pp, :type)

class FakePokemon
  attr_reader :name

  def initialize(name)
    @name = name
  end
end

class FakeBattler
  attr_reader :name, :pokemon, :moves

  def initialize(name)
    @name = name
    @pokemon = FakePokemon.new(name)
    @moves = [FakeMove.new(:THUNDERBOLT, "Thunderbolt", 10, 15, :ELECTRIC),
              FakeMove.new(:QUICK_ATTACK, "Quick Attack", 0, 30, :NORMAL)]
  end

  def fainted?
    false
  end
end

class FakeBattle
  attr_reader :battlers

  def initialize
    @battlers = [FakeBattler.new("PIKACHU")]
  end

  def trainerBattle?
    false
  end

  def pbCanChooseMove?(_idx, index, _show)
    index == 0
  end
end

class Scene_Battle
  attr_reader :battle, :reached

  def initialize
    @battle = FakeBattle.new
  end

  def pbCommandMenu(_idxBattler, _firstAction)
    @reached = :game_command
    2
  end

  def pbFightMenu(_idxBattler, _mega = false)
    @reached = :game_fight
    1
  end
end

susanoo_battle = SusanooCompanion.const_get(:SusanooBattle)
susanoo_battle.install

# --- the answers -----------------------------------------------------------

check("the command menu publishes the game's four commands") do
  scene = Scene_Battle.new
  SusanooHost.actions = ["command:0"]
  answer = scene.pbCommandMenu(0, true)
  state = SusanooHost.published["battle"]
  answer == 0 && state["kind"] == "command" && state["battler"] == "PIKACHU" &&
    state["commands"] == ["FIGHT", "BAG", "POKéMON", "RUN"] && scene.reached.nil?
end

check("RUN is the last command when the player moves first, CANCEL when not") do
  scene = Scene_Battle.new
  SusanooHost.actions = ["command:0"]
  scene.pbCommandMenu(0, false)
  SusanooHost.published["battle"]["commands"].last == "CANCEL"
end

check("the fight menu publishes the moves with their PP and type") do
  scene = Scene_Battle.new
  SusanooHost.actions = ["move:1"]
  answer = scene.pbFightMenu(0, false)
  moves = SusanooHost.published["battle"]["moves"]
  answer == 1 && moves.length == 2 && moves[0]["name"] == "Thunderbolt" &&
    moves[0]["pp"] == 10 && moves[1]["usable"] == false && scene.reached.nil?
end

check("cancelling the command menu answers what the game expects") do
  scene = Scene_Battle.new
  SusanooHost.actions = ["command:3"]
  scene.pbCommandMenu(0, false) == -1
end

check("back and mega answers are the fight menu's own codes") do
  scene = Scene_Battle.new
  SusanooHost.actions = ["move:-1"]
  back = scene.pbFightMenu(0, true)
  scene2 = Scene_Battle.new
  SusanooHost.actions = ["move:-2"]
  mega = scene2.pbFightMenu(0, true)
  back == -1 && mega == -2
end

check("a stale answer for the other menu is refused, and the game's window runs") do
  scene = Scene_Battle.new
  SusanooHost.actions = ["move:1"]
  answer = scene.pbCommandMenu(0, true)
  answer == 2 && scene.reached == :game_command
end

check("an index past the moves is refused, and the game's window runs") do
  scene = Scene_Battle.new
  SusanooHost.actions = ["move:9"]
  answer = scene.pbFightMenu(0, false)
  answer == 1 && scene.reached == :game_fight
end

check("a panel that never answers leaves the choice to the game") do
  scene = Scene_Battle.new
  SusanooHost.actions = []
  frames = 0
  Graphics.define_singleton_method(:update) do
    frames += 1
    raise "no fallback" if frames > 5
  end
  answer = scene.pbFightMenu(0, false)
  # The wait loop ends only when the player presses something; here the fake
  # input never does, so the loop must still be waiting after five frames.
  answer
rescue RuntimeError
  false
ensure
  Graphics.define_singleton_method(:update) { nil }
end

check("a key on the top screen gives the decision back to the game") do
  scene = Scene_Battle.new
  SusanooHost.actions = []
  Input.define_singleton_method(:trigger?) { |key| key == Input::USE }
  answer = scene.pbFightMenu(0, false)
  Input.define_singleton_method(:trigger?) { |_key| false }
  answer == 1 && scene.reached == :game_fight
end

puts($failures.zero? ? "all battle checks passed" : "#{$failures} battle check(s) failed")
exit($failures.zero? ? 0 : 1)
