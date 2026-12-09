# A small RGSS-shaped scene, written the way a game is written.
#
# It knows nothing about fibers, snapshots, JSON or wasm: the loop is the
# textbook RGSS main loop, it calls Graphics.update once per frame, reads input
# through Input.trigger?, and keeps its state in ordinary objects and ivars.
#
# The point it makes: `@alias` is not a copy of `@hero`, it is another name for
# the same object. Every frame moves the hero through the alias and reads it
# back through the primary name, and the two always resolve to one host id — so
# one scene record, mutated from both names, before and after a restore.

class Scene_Dialog
  LINES = [
    "Two names, one sprite.",
    "The ids belong to the host.",
    "The record keeps what changed.",
    "Only the deltas cross.",
  ].freeze

  def initialize
    @dialog_index = 0
    @dialog_open = false
    @frames = 0

    @window = Sprite.new("Graphics/Windowskin")
    @window.src_rect = [0, 0, 64, 48]
    @window.x = 80.0
    @window.y = 300.0
    @window.opacity = 255.0

    @face = Sprite.new("Graphics/Faces/Actor1")
    @face.src_rect = [0, 0, 64, 48]
    @face.x = 96.0
    @face.y = 308.0
    @face.opacity = 240.0
    @face.color = [0.0, 0.0, 0.0, 0.0]
    @face.tone = [0.0, 0.0, 0.0, 0.0]

    @hero = Sprite.new("Characters/Hero")
    @hero.src_rect = [0, 0, 64, 48]
    @hero.x = 200.0
    @hero.y = 160.0
    @hero.zoom_x = 1.0
    @hero.zoom_y = 1.0
    @hero.opacity = 255.0

    # The alias. Not `dup`, not a copy: the same object under another name.
    @alias = @hero
  end

  # Paint order, as the host draws it.
  def sprites
    [@window, @face, @hero]
  end

  def hud
    {
      "dialog_index" => @dialog_index,
      "dialog_open" => @dialog_open,
      # Both names are the same object, and the engine gives it one id.
      "alias_same" => @alias.equal?(@hero),
      "alias_id" => SpriteIds.of(@alias),
      "hero_id" => SpriteIds.of(@hero),
      "hero_x" => @hero.x,
      "hero_y" => @hero.y,
      "window_opacity" => @window.opacity,
      "face_mirror" => @face.mirror,
      "hero_bush_depth" => @hero.bush_depth,
      "updates" => @frames,
    }
  end

  def main
    loop do
      Graphics.update
      Input.update
      update
      break if $scene != self
    end
  end

  def update
    @frames += 1
    # Written through the alias, read through the primary name.
    @alias.x += 4.0
    # Written through the primary name.
    @hero.y += 2.0
    @window.opacity = [@window.opacity - 3.0, 96.0].max
    advance_dialog if Input.trigger?(:C)
    toggle_bush if Input.trigger?(:B)
    toggle_mirror if Input.trigger?(:M)
  end

  private

  def advance_dialog
    if @dialog_open
      @dialog_index += 1
      if @dialog_index >= LINES.size
        @dialog_open = false
        @dialog_index = 0
      end
    else
      @dialog_open = true
      @dialog_index = 0
    end
  end

  def toggle_bush
    @hero.bush_depth = @hero.bush_depth.zero? ? 12.0 : 0.0
    @hero.bush_opacity = @hero.bush_depth.zero? ? 0.0 : 128.0
  end

  def toggle_mirror
    @face.mirror = @face.mirror.zero? ? 1.0 : 0.0
  end
end
