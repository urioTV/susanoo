# Stand-in for the parts of Susanoo a real port writes in Rust.
#
# In the product this layer is `susanoo-app` + `susanoo-ruby`: `Graphics.update`
# blocks the game until the engine has drawn the frame, `Sprite#x=` reaches the
# Rust scene record through `Object::set`, and a bitmap is a host-owned id.
# Here it is Ruby, so the probe can show the *seam* without touching the
# product:
#
#   * the frame boundary is a guest-side `Fiber.yield`, created inside the
#     game's own call stack (no host unwind, no asyncify, no rewritten loop);
#   * at that boundary the guest emits one line of JSON — the frame number, its
#     input, and every sprite as a checked numeric id plus the properties that
#     changed since the previous frame. That record is the *only* thing that
#     crosses by text; the host turns it into the binary description the wasm32
#     scene module reads (`../src/desc.rs`);
#   * resource identities come from the host at boot (`SUSANOO_RESOURCE_TABLE`):
#     the guest holds integer ids and never a handle.
#
# This file is evaluated by the host, so it must not assume anything about the
# game beyond `$scene`.
require "json"

STDOUT.sync = true

# The host hands the guest its resource table as a JSON string at boot.
SUSANOO_RESOURCES = JSON.parse(SUSANOO_RESOURCE_TABLE)
SUSANOO_RESOURCES.freeze

# The raw property ids the engine's facade maps Ruby setters onto
# (`susanoo_scene::sprite::Prop`); `Object::set` takes exactly these.
module Prop
  X = 0
  Y = 1
  OX = 2
  OY = 3
  ZOOM_X = 4
  ZOOM_Y = 5
  MIRROR = 7
  BUSH_DEPTH = 8
  BUSH_OPACITY = 9
  OPACITY = 10
  BLEND_TYPE = 11
  INVERT = 12
end

# The host owns resource identities: the guest resolves a game-relative key to
# the id the host handed it, and never invents one.
module ResourceHost
  def self.id_for(key)
    SUSANOO_RESOURCES.fetch(key) do
      raise ArgumentError, "resource not in the host manifest: #{key.inspect}"
    end
  end
end

# Host-owned sprite ids, one per *object* (by identity): two names for the same
# sprite are one id, and so one retained scene record on the host.
module SpriteIds
  @ids = {}.compare_by_identity
  @next = 0

  class << self
    def of(object)
      @ids[object] ||= (@next += 1)
    end

    def count
      @ids.size
    end
  end
end

# A bitmap as the guest sees it: the host's resource id, nothing else.
class Bitmap
  attr_reader :key, :resource_id

  def initialize(key)
    @key = key
    @resource_id = ResourceHost.id_for(key)
  end
end

# The RGSS `Sprite` as far as this boundary is concerned: the properties live
# here, the host's scene record keeps them across frames, and `record` hands
# over only what changed since the previous frame (the way a setter reaches the
# facade). The rest — texture, size — is the host's to resolve from the id.
class Sprite
  attr_reader :bitmap

  def initialize(key)
    @bitmap = Bitmap.new(key)
    @props = {}
    @sent = {}
    @src_rect = [0, 0, 0, 0]
    @color = [0.0, 0.0, 0.0, 0.0]
    @tone = [0.0, 0.0, 0.0, 0.0]
    @pattern = false
  end

  def set(prop, value)
    @props[prop] = value.to_f
  end

  def [](prop)
    @props.fetch(prop, 0.0)
  end

  # The RGSS attribute names the facade maps onto property ids; a getter and a
  # setter each, exactly like the Ruby-visible class.
  ATTRIBUTES = {
    x: Prop::X,
    y: Prop::Y,
    zoom_x: Prop::ZOOM_X,
    zoom_y: Prop::ZOOM_Y,
    opacity: Prop::OPACITY,
    mirror: Prop::MIRROR,
    bush_depth: Prop::BUSH_DEPTH,
    bush_opacity: Prop::BUSH_OPACITY,
    blend_type: Prop::BLEND_TYPE,
    invert: Prop::INVERT,
  }.freeze

  ATTRIBUTES.each do |name, prop|
    define_method(name) { self[prop] }
    define_method("#{name}=") { |value| set(prop, value) }
  end

  attr_reader :src_rect, :color, :tone

  def src_rect=(rect)
    @src_rect = rect.map(&:to_i)
  end

  def color=(color)
    @color = color.map(&:to_f)
  end

  def tone=(tone)
    @tone = tone.map(&:to_f)
  end

  def pattern=(on)
    @pattern = !!on
  end

  # `[prop, value]` pairs whose value changed since the last description.
  def changed
    delta = @props.reject { |prop, value| @sent[prop] == value }
    @sent = @props.dup
    delta.map { |prop, value| [prop, value] }
  end

  def record
    {
      "id" => SpriteIds.of(self),
      "props" => changed,
      "resource" => @bitmap.resource_id,
      "src_rect" => @src_rect,
      "color" => @color,
      "tone" => @tone,
      "pattern" => @pattern,
    }
  end
end

# The simulated RGSS frame boundary.
module Graphics
  @frame = 0
  @pending = []

  class << self
    attr_reader :frame

    # One line of JSON per boundary, then the suspension. `Fiber.yield` returns
    # to whoever resumed the current fiber — the host's step eval.
    def update
      @frame += 1
      record = Susanoo.frame_record
      puts "SUSANOO_FRAME #{JSON.generate(record)}"
      @pending = Fiber.yield(record)
      @pending = [] unless @pending.is_a?(Array)
    end

    # The input the host handed in for the frame that is about to run.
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

    def keys
      @keys
    end
  end
end

# The host-side driver of the loop, and the frame record itself.
module Susanoo
  class << self
    def start(scene)
      $scene = scene
      $frame_fiber = Fiber.new { scene.main }
      self
    end

    # What the frontend calls once per frame, through rb-eval-string-protect.
    def step(keys)
      raise "the frame fiber is not alive" unless $frame_fiber&.alive?

      $frame_fiber.resume(keys)
    end

    # The record the guest hands the host at a boundary: the frame number, the
    # input, the game's own state and every sprite as an id plus its deltas.
    def frame_record
      sprites = $scene.sprites.map(&:record)
      {
        "frame" => Graphics.frame,
        "keys" => Input.keys.map(&:to_s),
        # Every sprite is registered by now, so this is the id space's size.
        "sprite_count" => SpriteIds.count,
        "sprites" => sprites,
      }.merge($scene.respond_to?(:hud) ? $scene.hud : {})
    end

    def state
      {
        "frames" => Graphics.frame,
        "fiber_alive" => $frame_fiber&.alive?,
        "sprite_ids" => SpriteIds.count,
      }
    end

    def summary
      JSON.generate(state.merge("hud" => $scene.hud))
    end
  end
end

puts "BOOT ruby=#{RUBY_VERSION} platform=#{RUBY_PLATFORM} " \
     "resources=#{SUSANOO_RESOURCES.size}"
