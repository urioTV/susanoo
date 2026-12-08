# A host-only stand-in for the RGSS1 classes the fixture uses, so its Ruby and PokeDaisy's companion preload can run on
# the host. It is NOT the engine: pictures are decoded here (8-bit RGBA / RGB PNG, filter 0 only), audio is only
# checked for the file, and nothing is drawn on a screen. Used by run.rb; the device checks are LEAD_VERIFY.md.
require "zlib"

module Graphics
  @frame_count = 0
  @hooks = []
  class << self
    attr_accessor :frame_count, :hooks, :frame_rate
    attr_writer :script
    def width; 640; end
    def height; 480; end

    # Advances one frame: the timeline's keys for the new frame, then the hooks (the runner reads the companion).
    def update
      Input.advance(@frame_count + 1, @script)
      @frame_count += 1
      @hooks.each(&:call)
      nil
    end
  end
  self.frame_rate = 60
end

module Input
  UP = 8
  DOWN = 2
  LEFT = 4
  RIGHT = 6
  A = 11
  B = 12
  C = 13
  X = 14
  Y = 15
  Z = 16
  L = 17
  R = 18

  @held = []
  @prev = []

  class << self
    def advance(frame, script)
      @prev = @held
      @held = script ? script.call(frame) : []
    end

    def update; nil; end
    def press?(button); @held.include?(button); end
    def trigger?(button); @held.include?(button) && !@prev.include?(button); end
  end
end

module System
  class << self
    attr_accessor :data_directory

    def puts(text)
      $stdout.puts(text)
      $stdout.flush
    end
  end
end

class Color
  attr_accessor :red, :green, :blue, :alpha

  def initialize(red, green, blue, alpha = 255)
    @red = red
    @green = green
    @blue = blue
    @alpha = alpha
  end
end

class Rect
  attr_accessor :x, :y, :width, :height

  def initialize(x, y, width, height)
    @x = x
    @y = y
    @width = width
    @height = height
  end
end

class Bitmap
  class << self
    attr_accessor :game_dir
  end

  attr_reader :width, :height

  def initialize(width_or_path, height = nil)
    if width_or_path.is_a?(String)
      load_png(File.join(Bitmap.game_dir, width_or_path))
    else
      @width = width_or_path
      @height = height
      @default = [0, 0, 0, 255]
      @pixels = {}
    end
  end

  def get_pixel(x, y)
    return Color.new(0, 0, 0, 0) if x.negative? || y.negative? || x >= @width || y >= @height
    r, g, b, a = @pixels.fetch(y * @width + x, @default)
    Color.new(r, g, b, a)
  end

  def fill_rect(x, y, w, h, color)
    rgba = [color.red.to_i, color.green.to_i, color.blue.to_i, color.alpha.to_i]
    if x <= 0 && y <= 0 && w >= @width && h >= @height
      @pixels.clear
      @default = rgba
      return
    end
    each_in(x, y, w, h) { |i| @pixels[i] = rgba }
  end

  def clear
    @pixels.clear
    @default = [0, 0, 0, 0]
  end

  # Copies the source rectangle; a transparent source pixel leaves the destination as it is (RGSS blends alpha, the
  # fixture only uses opaque pictures, so this is enough for what it checks).
  def blt(x, y, source, rect)
    rect.height.times do |sy|
      rect.width.times do |sx|
        dx = x + sx
        dy = y + sy
        next if dx.negative? || dy.negative? || dx >= @width || dy >= @height
        px = source.get_pixel(rect.x + sx, rect.y + sy)
        next if px.alpha.to_i.zero?
        @pixels[dy * @width + dx] = [px.red.to_i, px.green.to_i, px.blue.to_i, px.alpha.to_i]
      end
    end
  end

  def draw_text(*); nil; end
  def dispose; nil; end

  private

  def each_in(x, y, w, h)
    (y...(y + h)).each do |yy|
      next if yy.negative? || yy >= @height
      (x...(x + w)).each do |xx|
        next if xx.negative? || xx >= @width
        yield yy * @width + xx
      end
    end
  end

  def load_png(path)
    data = File.binread(path + (File.extname(path).empty? ? ".png" : ""))
    raise Errno::ENOENT, path unless data.start_with?("\x89PNG\r\n\x1a\n".b)
    pos = 8
    idat = "".b
    width = height = depth = ctype = nil
    while pos < data.bytesize
      len = data.byteslice(pos, 4).unpack1("N")
      type = data.byteslice(pos + 4, 4)
      body = data.byteslice(pos + 8, len)
      case type
      when "IHDR" then width, height, depth, ctype = body.unpack("NNCC")
      when "IDAT" then idat << body
      end
      pos += 12 + len
    end
    raise "#{path}: only 8-bit PNG" unless depth == 8 && [2, 6].include?(ctype)
    bpp = ctype == 6 ? 4 : 3
    raw = Zlib::Inflate.inflate(idat)
    stride = width * bpp + 1
    @width = width
    @height = height
    @default = [0, 0, 0, 0]
    @pixels = {}
    height.times do |y|
      row = raw.byteslice(y * stride, stride)
      raise "#{path}: PNG filter #{row.getbyte(0)} not supported by the host mock" unless row.getbyte(0).zero?
      width.times do |x|
        r, g, b = row.byteslice(1 + x * bpp, 3).unpack("C3")
        a = bpp == 4 ? row.getbyte(1 + x * bpp + 3) : 255
        @pixels[y * width + x] = [r, g, b, a]
      end
    end
  end
end

class Sprite
  attr_accessor :bitmap, :x, :y, :z, :visible

  def initialize
    @x = 0
    @y = 0
    @z = 0
    @visible = true
  end

  def dispose; @bitmap = nil; end
end

module Audio
  class << self
    attr_accessor :game_dir, :played

    def bgm_play(name, volume = 80, pitch = 100)
      file!(name)
      (@played ||= []) << ["bgm", name, volume, pitch]
    end

    def se_play(name, volume = 80, pitch = 100)
      file!(name)
      (@played ||= []) << ["se", name, volume, pitch]
    end

    def bgm_stop; nil; end

    private

    def file!(name)
      found = Dir.glob(File.join(game_dir, "#{name}.*")).first
      raise Errno::ENOENT, name unless found
    end
  end
end

RGSS_VERSION = "host-mock-1"
