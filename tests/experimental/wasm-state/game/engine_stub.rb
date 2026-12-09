# Stand-in for the parts of Susanoo a real port would write in Rust.
#
# In the product this layer is `susanoo-app` + `susanoo-ruby`: Graphics.update
# blocks the game until the engine has drawn the frame. Here it is Ruby, so the
# probe can show the *seam* without touching the product:
#
#   * the frame boundary is a guest-side Fiber.yield, created by Ruby inside the
#     game's own call stack (no host unwind, no asyncify, no rewriting of the
#     game loop);
#   * the host's next `rb-eval-string-protect` call resumes that exact fiber,
#     and the value it passes becomes the input of the frame it runs;
#   * resource identities come from the host at boot (`SUSANOO_RESOURCE_TABLE`);
#     the guest holds only those integer ids.
#
# This file is evaluated by the host, so it must not assume anything about the
# game beyond `$scene`.
require "json"

STDOUT.sync = true

# The host hands the guest its resource table as a JSON string at boot.
SUSANOO_RESOURCES = JSON.parse(SUSANOO_RESOURCE_TABLE)
SUSANOO_RESOURCES.freeze

module Graphics
  @frame = 0
  @pending = []

  class << self
    attr_reader :frame

    # The simulated RGSS frame boundary.
    #
    # `Fiber.yield` here is the whole trick: the suspension is created by the
    # guest, at any depth of the game's call stack, and it returns to whoever
    # resumed the current fiber. When the host's step eval resumes the frame
    # fiber, control returns to the host with the game suspended mid-frame.
    def update
      @frame += 1
      record = Frame.record
      # The frontend's frame result. In the product this is the Rust side of the
      # boundary reading the scene records; the probe prints it instead.
      Frame.emit(record)
      @pending = Fiber.yield(record)
      @pending = [] unless @pending.is_a?(Array)
    end

    # Input captured by the host for the frame that is about to run.
    def pending
      @pending
    end
  end
end

# Simulated RGSS input: the host's step value is the key set of one frame.
module Input
  @keys = []

  class << self
    def update
      @keys = Graphics.pending
    end

    def trigger?(key)
      @keys.include?(key)
    end

    def press?(key)
      @keys.include?(key)
    end

    def keys
      @keys
    end
  end
end

# The host owns resource identities. The guest resolves a game-relative key to
# the id the host handed it; it never invents an id and never holds a handle.
module ResourceHost
  @held = {}

  class << self
    def id_for(key)
      SUSANOO_RESOURCES.fetch(key) do
        raise ArgumentError, "resource not in the host manifest: #{key.inspect}"
      end
    end

    def hold(key)
      id = id_for(key)
      @held[id] = key
      id
    end

    def held
      @held.keys.sort
    end
  end
end

# A display object as the guest sees it: an id, nothing else.
class Bitmap
  attr_reader :resource_id, :key

  def initialize(key)
    @key = key
    @resource_id = ResourceHost.hold(key)
  end
end

# The engine's frame record: what the frontend gets at the boundary.
module Frame
  class << self
    def record
      hud = $scene.respond_to?(:hud) ? $scene.hud : {}
      {
        "frame" => Graphics.frame,
        "keys" => Input.keys.map(&:to_s),
        "fiber" => Fiber.current.equal?($frame_fiber) ? "outer" : "nested",
        "stack" => Fiber.current.backtrace.first(6) || [],
      }.merge(hud)
    end

    def emit(record)
      puts "FRAME #{JSON.generate(record)}"
    end
  end
end

# The host-side driver of the game loop. `start` puts the game's ordinary main
# loop on a fiber the host owns; `step` is what the frontend calls once per
# frame, through rb-eval-string-protect.
module Susanoo
  class << self
    def start(scene)
      $scene = scene
      $frame_fiber = Fiber.new { scene.main }
      self
    end

    def step(keys)
      raise "the frame fiber is not alive" unless $frame_fiber&.alive?

      $frame_fiber.resume(keys)
    end

    # Counterpart of `step` for a nested fiber: the guest itself resumes that
    # one, so its yields are guest-internal. Used by the nested-fiber probe.
    def resume_nested(keys = nil)
      $nested_fiber.resume(keys)
    end

    def state
      {
        "frames" => Graphics.frame,
        "fiber_alive" => $frame_fiber&.alive?,
        "resources" => ResourceHost.held,
      }
    end

    def summary
      hud = $scene.respond_to?(:hud) ? $scene.hud : {}
      JSON.generate(state.merge("hud" => hud))
    end
  end
end

puts "BOOT ruby=#{RUBY_VERSION} platform=#{RUBY_PLATFORM} " \
     "resources=#{SUSANOO_RESOURCES.size}"
