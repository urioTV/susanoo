# The frame probe's game: the production Graphics, Input, Viewport and Sprite
# classes, driven one frame at a time from the host.
#
# `Graphics.update` is the engine's own; the wrapper only adds the guest's frame
# boundary (a host-side preload, not a second implementation of the class).

module Susanoo
  module Frame
    @probe = nil
    class << self
      attr_accessor :probe

      def install
        singleton = class << Graphics; self; end
        singleton.alias_method(:__susanoo_update, :update)
        singleton.define_method(:update) do
          __susanoo_update
          Fiber.yield(Susanoo::Frame.probe ? Susanoo::Frame.probe.call : "")
        end
      end

      # One host step: resume the game for one frame, the record it yields back.
      def step
        @game.resume
      end

      def start
        @game = Fiber.new { yield_game }
      end
    end
  end
end

def yield_game
  viewport = Viewport.new(8, 16, 320, 240)
  sprite = Sprite.new(viewport)
  sprite.x = 100
  sprite.y = 60
  sprite.z = 3
  Susanoo::Frame.probe = lambda do
    [Graphics.frame_count, Graphics.frame_rate, sprite.x, sprite.y, sprite.z,
     Input.dir4, sprite.viewport.rect.width].join(",")
  end
  loop do
    sprite.x += 4 if Input.trigger?(Input::RIGHT)
    sprite.y -= 2 if Input.trigger?(Input::UP)
    Graphics.update
  end
end

Susanoo::Frame.install
Susanoo::Frame.start
