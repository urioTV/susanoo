# A small RGSS-shaped game, written the way an RGSS game is written.
#
# It knows nothing about fibers, snapshots or the host: the loop is the ordinary
# RGSS main loop, it calls Graphics.update once per frame, reads input through
# Input.trigger?, and keeps its state in ordinary Ruby objects, ivars and local
# variables. The only engine call at the end is Susanoo.start, the analogue of
# SceneManager.run(Scene_Title.new).
#
# The probe interleaves three things a real game does:
#   * a multi-line message window advanced by :C, one line per frame;
#   * a three-round battle advanced by :B, one round per frame, inside a
#     begin/rescue/ensure region and with live locals across the yields;
#   * a :ABORT key that raises Interrupt *after* a restore, so the rescue and
#     ensure of a region created before the snapshot have to run afterwards.

class Game_Battler
  attr_reader :hp

  def initialize
    @hp = 60
  end

  def damage(amount)
    @hp = [@hp - amount, 0].max
  end
end

class Window_Message
  attr_reader :index, :lines

  def initialize(lines, log)
    @lines = lines
    @log = log
    @index = 0
    @open = false
    @windowskin = Bitmap.new("Graphics/Windowskin")
  end

  def open?
    @open
  end

  def start
    @open = true
    @index = 0
  end

  def close
    @open = false
    @log << "dialog_closed"
  end

  def update
    return unless @open
    return unless Input.trigger?(:C)

    @index += 1
    close if @index >= @lines.size
  end

  def resource_id
    @windowskin.resource_id
  end
end

class Scene_Map
  DIALOG = [
    "Susanoo frame spike.",
    "The dialog yields mid-frame.",
    "Save here, restore elsewhere.",
  ].freeze

  def initialize
    @battler = Game_Battler.new
    @shown = []
    @window = Window_Message.new(DIALOG, @shown)
    @tileset = Bitmap.new("Graphics/Tilesets/Field")
    @battle_round = 0
    @battle_log = []
  end

  # The ordinary RGSS main loop. Not rewritten for the spike.
  def main
    loop do
      Graphics.update
      Input.update
      update
      break if $scene != self
    end
  end

  def update
    was_open = @window.open?
    @window.update
    if Input.trigger?(:B) && !@window.open?
      battle
    elsif Input.trigger?(:C) && !@window.open? && !was_open
      @window.start
    end
  end

  # Three battle rounds, one frame each. The begin/rescue/ensure region and the
  # locals `round` and `log` live across those frame yields, so a snapshot taken
  # between rounds has to restore the VM's rescue/ensure tags and these locals
  # as well as the game objects.
  def battle
    round = 0
    log = []
    begin
      while round < 3 && @battler.hp > 0
        round += 1
        @battler.damage(10 + (round * 5))
        log << "round#{round}"
        # Published only so the frame record can show the live local's value.
        @battle_round = round
        @battle_log = log.dup
        Graphics.update
        Input.update
        raise Interrupt, "aborted in round #{round}" if Input.trigger?(:ABORT)
      end
    rescue Interrupt => e
      @shown << "rescue:#{e.message}"
    ensure
      @shown << "ensure:battle(#{log.join(',')})hp=#{@battler.hp}"
    end
    @shown << "battle_returned"
  end

  # What the engine reports for this frame; a real port reads the same state
  # through its own records.
  def hud
    {
      "hp" => @battler.hp,
      "dialog" => @window.open?,
      "dialog_index" => @window.index,
      "battle_round" => @battle_round,
      "battle_log" => @battle_log,
      "shown" => @shown,
      "resources" => [@tileset.resource_id, @window.resource_id],
    }
  end
end

Susanoo.start(Scene_Map.new)
