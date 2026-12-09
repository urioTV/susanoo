# The nested-fiber fixture: an ordinary RGSS-shaped scene that runs a cutscene
# in a *second* Ruby fiber, resumed by the guest itself (Scene_Map#update), while
# the main loop keeps calling Graphics.update on the fiber the host owns.
#
# It exists to answer one question with evidence: when Graphics.update is
# implemented as Fiber.yield, which yields reach the host? A yield returns to
# whichever fiber resumed the current one, so a frame yield made inside a nested
# fiber goes back to the guest code that resumed it, never to the host.

class Cutscene
  ROUNDS = 4

  attr_reader :index, :log

  def initialize
    @index = 0
    @log = []
    @fiber = Fiber.new do
      while @index < ROUNDS
        @index += 1
        @log << "round#{@index}"
        Graphics.update # a frame boundary inside a nested fiber
        @log << "resumed#{@index}"
      end
      @log << "done"
      :done
    end
    $nested_fiber = @fiber
  end

  def running?
    @fiber.alive?
  end

  # The guest resumes its own fiber: this call returns at the nested
  # Graphics.update yield, so that frame never becomes a host boundary.
  def step
    @fiber.resume
  end
end

class Scene_Map
  def initialize
    @cutscene = Cutscene.new
    @tileset = Bitmap.new("Graphics/Tilesets/Field")
    @marks = []
  end

  def main
    loop do
      Graphics.update # the host-visible frame
      Input.update
      update
      break if $scene != self
    end
  end

  def update
    @cutscene.step if @cutscene.running?
    @marks << "update#{Graphics.frame}"
  end

  def hud
    {
      "cutscene_index" => @cutscene.index,
      "cutscene_log" => @cutscene.log,
      "marks" => @marks,
      "resources" => [@tileset.resource_id],
    }
  end
end

Susanoo.start(Scene_Map.new)
