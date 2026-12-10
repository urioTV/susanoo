# RGSS1 entry point for the Susanoo audio/movie smoke-test game.
$sanity_ok = 0
$sanity_fail = 0
$sanity_step = "boot"

def sanity(step)
  $sanity_step = step
  if $sanity_label
    $sanity_label.bitmap.clear
    $sanity_label.bitmap.draw_text(0, 0, 600, 48, "Susanoo test: #{step}", 0)
  end
  yield
  $sanity_ok += 1
  System.puts("SANITY: OK #{step}")
rescue Exception => e
  $sanity_fail += 1
  System.puts("SANITY: FAIL #{step} #{e.class}: #{e.message}")
end

def wait(frames)
  frames.times { Graphics.update; Input.update }
end

# The picture each render scene ends on, saved as a golden for the Rust
# engine to be compared with (tests/golden/). The saved frames are the ones
# the host draws exactly as the engine did. Written under System.data_directory,
# never into the game folder.
def golden(set, name)
  dir = File.join(System.data_directory, "golden")
  Dir.mkdir(dir) unless File.directory?(dir)
  dir = File.join(dir, set)
  Dir.mkdir(dir) unless File.directory?(dir)
  snap = Graphics.snap_to_bitmap
  snap.to_file(File.join(dir, "#{name}.png"))
  snap.dispose
  System.puts("SANITY: INFO golden #{set}/#{name}")
rescue Exception => e
  System.puts("SANITY: INFO golden #{set}/#{name} not saved: #{e.class}: #{e.message}")
end

begin
  Graphics.frame_rate = 40 if Graphics.respond_to?(:frame_rate=)
  $sanity_label = Sprite.new
  $sanity_label.bitmap = Bitmap.new(640, 80)
  $sanity_label.x = 8
  $sanity_label.y = 8
  sanity("boot") do
    version = defined?(RGSS_VERSION) ? RGSS_VERSION : "unavailable"
    System.puts("SANITY: INFO boot frame_rate=#{Graphics.frame_rate} size=#{Graphics.width}x#{Graphics.height} rgss=#{version}")
  end

  # Ruby classes written in Rust (crates/susanoo-ruby) are defined.
  sanity("rust_ruby") do
    raise "Susanoo.engine is #{Susanoo.engine.inspect}" unless Susanoo.engine == "rust"
  end

  # HTTPLite through the host (ureq with TLS). The native engine needs the
  # network; the WASI guest has none by design (`http_host`'s wasi branch answers
  # "network unavailable"), and that refusal is what is checked there, so a
  # guest that suddenly reached the network is a regression too.
  sanity("http") do
    if Susanoo.guest?
      failed = nil
      begin
        HTTPLite.get("https://www.google.com/generate_204")
      rescue Exception => e
        failed = e
      end
      raise "the WASI guest reached the network" unless failed
      raise "unexpected offline error #{failed.class}: #{failed.message}" unless
        failed.message.include?("network unavailable")
      System.puts("SANITY: INFO http wasi=offline #{failed.class}: #{failed.message}")
    else
      res = HTTPLite.get("https://www.google.com/generate_204")
      raise "status #{res[:status]}" unless res[:status] == 204
      System.puts("SANITY: INFO http headers=#{res[:headers].keys.first(3).inspect}")
    end
  end

  sanity("bgm") do
    Audio.bgm_play("Audio/BGM/loop", 80, 100)
    wait(Graphics.frame_rate * 2)
    pos = Audio.respond_to?(:bgm_pos) ? Audio.bgm_pos : nil
    System.puts("SANITY: INFO bgm_pos=#{pos.inspect}")
    raise "bgm_pos did not advance" if pos && pos <= 0
  end
  sanity("bgm_loop") do
    first = Audio.respond_to?(:bgm_pos) ? Audio.bgm_pos : nil
    wait(Graphics.frame_rate * 5)
    second = Audio.respond_to?(:bgm_pos) ? Audio.bgm_pos : nil
    System.puts("SANITY: INFO bgm_loop before=#{first.inspect} after=#{second.inspect}")
  end
  sanity("bgs") { Audio.bgs_play("Audio/BGS/rain", 60); wait(Graphics.frame_rate); Audio.bgs_stop }
  sanity("me") { Audio.me_play("Audio/ME/jingle"); wait(Graphics.frame_rate * 2) }
  sanity("se") do
    5.times { Audio.se_play("Audio/SE/beep"); Graphics.update; Input.update }
    Audio.se_play("Audio/SE/beep", 80, 50)
    Audio.se_play("Audio/SE/beep", 80, 150)
    wait(4)
  end
  sanity("bgm_fade") { Audio.bgm_fade(1000); wait((Graphics.frame_rate * 1.5).to_i) }
  sanity("mp3") { Audio.bgm_play("Audio/BGM/plain"); wait(Graphics.frame_rate); Audio.bgm_stop }
  # MIDI has no samples of its own: it needs a General MIDI bank, which
  # Susanoo bundles, so this must play without any setup. Without a bank the
  # stream is refused and the position never leaves zero.
  sanity("midi") do
    Audio.bgm_play("Audio/BGM/song", 80, 100)
    wait(Graphics.frame_rate * 2)
    pos = Audio.respond_to?(:bgm_pos) ? Audio.bgm_pos : nil
    System.puts("SANITY: INFO midi_pos=#{pos.inspect}")
    raise "MIDI did not render (no SoundFont?)" if pos && pos <= 0
    Audio.bgm_stop
  end
  sanity("missing_file") do
    raised = false
    begin; Audio.se_play("Audio/SE/does_not_exist"); rescue; raised = true; end
    raise "missing audio did not raise" unless raised
  end
  sanity("movie") { Graphics.play_movie("Movies/clip.ogv", 100) }
  # A 4:4:4 movie: theoraplay could not play it and refused it (it used to
  # abort the process); Susanoo's decoder plays it. Either way the game must
  # go on.
  sanity("movie_unsupported") do
    begin
      Graphics.play_movie("Movies/clip444.ogv", 100)
    rescue StandardError
      # Refused with an error: also fine.
    end
  end

  # Pictures are decoded by Susanoo's Rust host (bitmap_decode.rs).
  # Every pixel of the PNG is checked, alpha included.
  sanity("image_png") do
    b = Bitmap.new("Graphics/Pictures/rgba")
    raise "size #{b.width}x#{b.height}" unless b.width == 2 && b.height == 2
    want = { [0, 0] => [255, 0, 0, 255], [1, 0] => [0, 255, 0, 128],
             [0, 1] => [0, 0, 255, 0], [1, 1] => [10, 20, 30, 255] }
    want.each do |(x, y), rgba|
      c = b.get_pixel(x, y)
      got = [c.red, c.green, c.blue, c.alpha].map(&:to_i)
      # A fully transparent pixel may come back with its colour dropped.
      got = got[3..3] if rgba[3] == 0
      exp = rgba[3] == 0 ? [0] : rgba
      raise "pixel #{x},#{y}: #{got.inspect} != #{exp.inspect}" unless got == exp
    end
  end
  # Lossy and plain formats: one solid colour, within the codec's error. The
  # files come from ffmpeg through YUV, so even BMP is a step or two off; the
  # GIF's palette is ffmpeg's, so only its size is checked (the image crate reads it).
  [["image_jpg", "solid.jpg", 8], ["image_bmp", "solid.bmp", 3], ["image_gif", "solid.gif", nil]].each do |step, name, tolerance|
    sanity(step) do
      b = Bitmap.new("Graphics/Pictures/#{name}")
      raise "size #{b.width}x#{b.height}" unless b.width == 16 && b.height == 16
      next unless tolerance
      c = b.get_pixel(8, 8)
      got = [c.red, c.green, c.blue].map(&:to_i)
      off = got.zip([0x33, 0x66, 0x99]).map { |g, w| (g - w).abs }.max
      raise "pixel #{got.inspect} is #{off} off" if off > tolerance
    end
  end
  # An animated bitmap plays on its own: nothing but the frames passing moves
  # it (the host steps every bitmap's animation once a frame).
  sanity("bitmap_animation") do
    b = Bitmap.new(8, 8)
    3.times { |i| f = Bitmap.new(8, 8); f.fill_rect(0, 0, 8, 8, Color.new(i * 80, 0, 0)); b.add_frame(f) }
    b.frame_rate = 20
    b.looping = true
    b.play
    seen = []
    (Graphics.frame_rate).times { Graphics.update; seen << b.current_frame }
    b.dispose
    System.puts("SANITY: INFO bitmap_animation frames=#{seen.uniq.sort.inspect}")
    raise "no frame advanced: #{seen.uniq.inspect}" if seen.uniq.size < 2
  end
  # Disposing an attached bitmap leaves its holders alive and still holding
  # it, and drawing them afterwards is harmless.
  sanity("dispose_cascade") do
    b = Bitmap.new(8, 8)
    s = Sprite.new; s.bitmap = b
    w = Window.new; w.windowskin = b; w.contents = b
    t = Tilemap.new; t.tileset = b; t.autotiles[0] = b
    b.dispose
    held = [s.bitmap, w.windowskin, w.contents, t.tileset, t.autotiles[0]].map { |x| x.equal?(b) }
    alive = [s, w, t].map(&:disposed?)
    Graphics.update; Graphics.update
    [s, w, t].each(&:dispose)
    System.puts("SANITY: INFO dispose_cascade held=#{held.inspect} disposed=#{alive.inspect}")
    raise "holders #{alive.inspect}" unless alive == [false, false, false]
    raise "held #{held.inspect}" unless held.all?
  end
  # The name finds the file without its extension, in any case (the path cache).
  sanity("image_name") do
    b = Bitmap.new("graphics/Pictures/RGBA")
    raise "size #{b.width}x#{b.height}" unless b.width == 2 && b.height == 2
  end
  # A name no file can mean: Errno::ENOENT, with the name, as the engine raised it.
  sanity("image_missing") do
    failed = nil
    begin; Bitmap.new("Graphics/Pictures/does_not_exist"); rescue Exception => e; failed = e; end
    raise "a missing picture did not raise" unless failed
    raise "a missing picture raised #{failed.class}" unless failed.is_a?(Errno::ENOENT)
  end
  # A file that is found but is no picture raises the decoder's error, not ENOENT.
  sanity("image_corrupt") do
    failed = nil
    begin; Bitmap.new("Graphics/Pictures/broken"); rescue Exception => e; failed = e; end
    raise "a damaged picture loaded" unless failed
    System.puts("SANITY: INFO image_corrupt #{failed.class}: #{failed.message}")
    raise "a found picture reported as missing" if failed.is_a?(Errno::ENOENT)
  end
  sanity("image_to_file") do
    if Bitmap.method_defined?(:to_file)
      b = Bitmap.new(4, 4)
      b.fill_rect(0, 0, 4, 4, Color.new(200, 100, 50, 255))
      path = System.data_directory + "/sanity-shot.png"
      File.delete(path) if File.exist?(path)
      b.to_file(path)
      head = File.binread(path, 8)
      raise "no PNG written" unless head == "\x89PNG\r\n\x1a\n".b
      File.delete(path)
    end
  end

  # The host owns both texture-backed and oversized CPU bitmaps. Exercise
  # writes after cached reads, independent copies, raw replacement, and
  # operations across the device's texture boundaries in both directions.
  sanity("bitmap_store") do
    rgba = lambda { |b, x, y| c = b.get_pixel(x, y); [c.red, c.green, c.blue, c.alpha].map(&:to_i) }
    [[8, 4], [20000, 4], [4, 20000]].each do |w, h|
      b = Bitmap.new(w, h)
      raise "new bitmap not clear" unless rgba.call(b, 0, 0) == [0, 0, 0, 0]
      b.fill_rect(0, 0, w, h, Color.new(30, 60, 90, 255))
      b.set_pixel(w - 1, h - 1, Color.new(10, 20, 30, 128))
      raise "write after read" unless rgba.call(b, w - 1, h - 1) == [10, 20, 30, 128]
      copy = b.clone
      b.clear
      raise "copy aliases original" unless rgba.call(copy, w - 1, h - 1) == [10, 20, 30, 128]
      b.blt(0, 0, copy, Rect.new(0, 0, w, h))
      raise "full CPU source blit" unless b.raw_data == copy.raw_data
      b.raw_data = copy.raw_data
      raise "raw replacement" unless b.raw_data == copy.raw_data
      patch = Bitmap.new(1, 1)
      patch.blt(0, 0, b, Rect.new(w - 1, h - 1, 1, 1))
      raise "CPU source crop" unless rgba.call(patch, 0, 0) == [10, 20, 30, 128]
      scaled = Bitmap.new(8, 4)
      scaled.stretch_blt(Rect.new(0, 0, 8, 4), b, Rect.new(0, 0, w, h))
      raise "scaled CPU source" unless rgba.call(scaled, 4, 2) == [30, 60, 90, 255]
      border = Bitmap.max_size - 2
      ref = Bitmap.new(5, 5)
      ref.fill_rect(0, 0, 5, 5, Color.new(30, 60, 90))
      if w > border || h > border
        ref.set_pixel(2, 2, Color.new(240, 0, 0))
        b.set_pixel(w > h ? border - 1 : 1, w > h ? 1 : border - 1, Color.new(240, 0, 0))
      end
      b.blur; ref.blur
      (-1..1).each do |offset|
        if w > border
          raise "horizontal blur seam" unless rgba.call(b, border - 1 + offset, 1) == rgba.call(ref, 2 + offset, 2)
        elsif h > border
          raise "vertical blur seam" unless rgba.call(b, 1, border - 1 + offset) == rgba.call(ref, 2, 2 + offset)
        end
      end
      raise "uniform blur" unless rgba.call(b, w / 2, h / 2) == [30, 60, 90, 255]
      [scaled, ref, patch, copy, b].each(&:dispose)
    end
    original = Bitmap.new(2, 2)
    original.fill_rect(0, 0, 2, 2, Color.new(255, 0, 0))
    frame = Bitmap.new(2, 2)
    frame.fill_rect(0, 0, 2, 2, Color.new(0, 255, 0))
    original.add_frame(frame)
    original.goto_and_stop(1)
    clone = original.clone
    clone.goto_and_stop(1)
    snap = clone.snap_to_bitmap
    first = original.snap_to_bitmap(0)
    raise "animation copy" unless rgba.call(snap, 0, 0) == [0, 255, 0, 255]
    raise "animation first frame" unless rgba.call(first, 0, 0) == [255, 0, 0, 255]
    original.remove_frame(0)
    raise "removed frame pixels" unless rgba.call(original, 0, 0) == [0, 255, 0, 255]
    [first, snap, clone, original, frame].each(&:dispose)
  end

  sanity("bitmap_extended") do
    rgba = lambda { |b, x, y| c = b.get_pixel(x, y); [c.red, c.green, c.blue, c.alpha].map(&:to_i) }
    gif = Bitmap.new("Graphics/Pictures/animated.gif")
    raise "GIF frame count #{gif.frame_count}" unless gif.animated? && gif.frame_count == 2
    red = gif.snap_to_bitmap(0); blue = gif.snap_to_bitmap(1)
    raise "GIF first frame" unless rgba.call(red, 8, 8)[0] > 200
    raise "GIF second frame" unless rgba.call(blue, 8, 8)[2] > 150 && rgba.call(blue, 8, 8)[0] < 30
    gif.goto_and_stop(1)
    target = Bitmap.new(16, 16); target.blt(0, 0, gif, Rect.new(0, 0, 16, 16))
    raise "animated blit source sync" unless target.raw_data == blue.raw_data
    gif.previous_frame; raise "previous frame" unless gif.current_frame == 0
    gif.next_frame; raise "next frame" unless gif.current_frame == 1
    gif.looping = false; gif.frame_rate = 0
    gif.play; wait(3); raise "play state" unless gif.playing
    gif.stop; raise "stop state" if gif.playing
    gif.remove_frame(0)
    raise "GIF became static" if gif.animated?
    raise "GIF last frame pixels" unless gif.raw_data == blue.raw_data
    [red, blue, gif, target].each(&:dispose)

    low = Bitmap.new(64, 32); high = Bitmap.new(128, 64); low.hires = high
    low.fill_rect(0, 0, 64, 32, Color.new(20, 40, 60, 128))
    raise "hires pixel average" unless rgba.call(low, 1, 1) == [20, 40, 60, 128]
    clone = low.clone; low.clear
    raise "hires clone independence" unless rgba.call(clone, 1, 1) == [20, 40, 60, 128]
    clone._kgl_compress_alpha
    raise "hires alpha compression" unless clone.hires.raw_data.bytes.first(4) == [10, 20, 30, 0]
    low.font.size = 16
    low.draw_text(0, 0, 64, 32, "Hires")
    raise "hires text target" unless high.raw_data.bytes.each_slice(4).any? { |p| p[3] > 0 }
    raise "low-resolution text untouched" unless low.raw_data.bytes.all? { |b| b == 0 }
    clone.dispose; low.dispose; high.dispose
  end

  # Marshal forms of Table, Color, Tone and Rect (Rust where hosted): every
  # map and save is made of them. A damaged table must raise, not crash.
  sanity("marshal") do
    t = Table.new(3, 2, 2)
    t[0, 0, 0] = 1; t[2, 1, 1] = -7; t[1, 1, 0] = 32000
    data = Marshal.dump([t, Color.new(10, 20, 30, 40), Tone.new(-5, 6, -7, 8), Rect.new(-1, 2, 300, 400)])
    t2, c, tone, r = Marshal.load(data)
    raise "table size" unless [t2.xsize, t2.ysize, t2.zsize] == [3, 2, 2]
    raise "table values" unless [t2[0, 0, 0], t2[2, 1, 1], t2[1, 1, 0], t2[1, 0, 1]] == [1, -7, 32000, 0]
    raise "color #{c.inspect}" unless [c.red, c.green, c.blue, c.alpha] == [10, 20, 30, 40]
    raise "tone #{tone.inspect}" unless [tone.red, tone.green, tone.blue, tone.gray] == [-5, 6, -7, 8]
    raise "rect #{r.inspect}" unless [r.x, r.y, r.width, r.height] == [-1, 2, 300, 400]
    # Cut the table short: loading must raise.
    bad = Marshal.dump(Table.new(4, 4, 1))
    raised = false
    begin
      Marshal.load(bad[0, bad.bytesize - 2])
    rescue StandardError, TypeError
      raised = true
    end
    raise "a damaged table loaded" unless raised
  end

  # Game.rgssad is mounted before the folder (PhysFS upstream, Rust where
  # hosted): a file only in the archive is found, and the archive's copy of a
  # file in both wins.

  # The value classes are Ruby classes written in Rust now: what a game can
  # observe of them must not have moved. These are the two things the desktop
  # surface dump caught when they did.
  sanity("etc_surface") do
    # Extra arguments beyond the four are accepted and ignored, as the C++ did.
    c = Color.new(1, 2, 3, 4, 5, 6)
    raise "color extras #{c.inspect}" unless [c.red, c.green, c.blue, c.alpha] == [1, 2, 3, 4]
    t = Tone.new(-1, 2, -3, 4, 5)
    raise "tone extras #{t.inspect}" unless [t.red, t.green, t.blue, t.gray] == [-1, 2, -3, 4]
    r = Rect.new(1, 2, 3, 4, 5)
    raise "rect extras #{r.inspect}" unless [r.x, r.y, r.width, r.height] == [1, 2, 3, 4]
    # Rect's four values are ints: they truncate toward zero on the way in, and
    # the Marshal form carries the truncated values.
    r = Rect.new(1.9, 2.9, 3.9, 4.9)
    raise "rect truncation #{r.inspect}" unless [r.x, r.y, r.width, r.height] == [1, 2, 3, 4]
    r = Rect.new(-1.9, -2.9, -3.9, -4.9)
    raise "rect negative truncation #{r.inspect}" unless [r.x, r.y, r.width, r.height] == [-1, -2, -3, -4]
    r = Rect.new(1, 2, 3, 4)
    r.x = 7.8
    raise "rect setter #{r.inspect}" unless r.x == 7
    # A setter returns its argument, as the C++ did.
    raised = begin
      Color.new(nil)
      false
    rescue TypeError
      true
    end
    raise "Color.new(nil) was accepted" unless raised
  end

  # The pixel operations are Ruby methods over the host's bitmaps now; these are
  # the values they must produce on a real device.
  sanity("bitmap_values") do
    b = Bitmap.new(4, 4)
    blank = b.get_pixel(0, 0)
    raise "a new bitmap is not transparent #{blank.inspect}" unless [blank.red, blank.green, blank.blue, blank.alpha] == [0, 0, 0, 0]
    b.fill_rect(1, 1, 2, 2, Color.new(10, 20, 30, 255))
    inside = b.get_pixel(1, 1)
    raise "fill_rect #{inside.inspect}" unless [inside.red, inside.green, inside.blue, inside.alpha] == [10, 20, 30, 255]
    outside = b.get_pixel(0, 0)
    raise "fill_rect spilled" unless [outside.red, outside.green, outside.blue, outside.alpha] == [0, 0, 0, 0]
    # Out-of-range writes are ignored rather than fatal.
    b.set_pixel(-1, 0, Color.new(255, 0, 0, 255))
    b.set_pixel(9, 9, Color.new(255, 0, 0, 255))
    raise "set_pixel out of range wrote" unless b.get_pixel(0, 0).red == 0
    b.set_pixel(0, 0, Color.new(1, 2, 3, 4))
    pixel = b.get_pixel(0, 0)
    raise "set_pixel #{pixel.inspect}" unless [pixel.red, pixel.green, pixel.blue, pixel.alpha] == [1, 2, 3, 4]
    raise "raw_data size" unless b.raw_data.bytesize == 4 * 4 * 4
    # A copy owns its pixels.
    copy = b.clone
    copy.set_pixel(0, 0, Color.new(9, 9, 9, 255))
    raise "clone shares pixels" unless b.get_pixel(0, 0).red == 1
    raise "clone size" unless [copy.width, copy.height] == [4, 4]
    # A one-pixel source stretched over the target: nearest sampling.
    small = Bitmap.new(1, 1)
    small.set_pixel(0, 0, Color.new(40, 50, 60, 255))
    target = Bitmap.new(3, 3)
    target.stretch_blt(Rect.new(0, 0, 3, 3), small, Rect.new(0, 0, 1, 1))
    stretched = target.get_pixel(2, 2)
    raise "stretch_blt #{stretched.inspect}" unless [stretched.red, stretched.green, stretched.blue] == [40, 50, 60]
    # Drawing onto itself must not read what it has already written.
    cube = Bitmap.new(2, 2)
    cube.fill_rect(0, 0, 1, 2, Color.new(7, 7, 7, 255))
    cube.blt(1, 0, cube, Rect.new(0, 0, 1, 2))
    raise "blt onto itself #{cube.get_pixel(1, 0).red}" unless cube.get_pixel(1, 0).red == 7
    b.dispose
    raise "disposed?" unless b.disposed?
    raised = begin
      b.get_pixel(0, 0)
      false
    rescue RGSSError
      true
    end
    raise "a disposed bitmap still drew" unless raised
  end
  sanity("archive") do
    packed = Bitmap.new("Graphics/Pictures/packed")
    c = packed.get_pixel(1, 1)
    raise "packed pixel #{[c.red, c.green, c.blue].inspect}" unless [c.red, c.green, c.blue].map(&:to_i) == [10, 20, 30]
    shadow = Bitmap.new("Graphics/Pictures/shadow")
    c = shadow.get_pixel(0, 0)
    got = [c.red, c.green, c.blue].map(&:to_i)
    raise "shadow is #{got.inspect}, the archive's red must win" unless got == [255, 0, 0]
    # Case-insensitive names through the path cache.
    Bitmap.new("graphics/pictures/PACKED")
  end

  # A bitmap remembers which of its pixels are not transparent ("tainted"), so
  # an opaque blit onto a cleared part can skip blending. The pixels below
  # depend on that bookkeeping (pixman upstream, Rust where hosted); the INFO
  # line must be the same on both.
  sanity("tainted") do
    src = Bitmap.new(4, 4)
    src.fill_rect(0, 0, 4, 4, Color.new(0, 255, 0, 128))
    dst = Bitmap.new(8, 4)
    dst.fill_rect(0, 0, 8, 4, Color.new(255, 0, 0, 255))
    dst.clear_rect(0, 0, 4, 4)
    dst.blt(0, 0, src, src.rect)
    dst.blt(4, 0, src, src.rect)
    dst.fill_rect(6, 2, 2, 2, Color.new(0, 0, 255, 255))
    dst.clear_rect(6, 0, 2, 2)
    dst.blt(5, 1, src, Rect.new(0, 0, 2, 2))
    px = [[1, 1], [5, 1], [6, 1], [6, 3], [7, 0], [2, 3]].map do |x, y|
      c = dst.get_pixel(x, y)
      "#{x},#{y}=" + [c.red, c.green, c.blue, c.alpha].map(&:to_i).join("/")
    end
    System.puts("SANITY: INFO tainted #{px.join(' ')}")
  end

  # Pokémon Essentials saves through System.data_directory: SaveData writes
  # Game.rxdata there, and Infinite Fusion's MultiSaves adds slots ("File A",
  # "Auto 1") and backups. A save must never land in the game folder, which
  # Susanoo keeps read-only, and the launcher counts what is left behind.
  #
  # The game folder is measured directly, before and after the writes: a bare
  # `File.file?` name would be answered by the save overlay from the save root
  # (crates/susanoo-ruby/src/filesystem.rs), so it can never show a leak. The
  # native engine enters the game folder (`.`); the WASI guest has it at
  # `/game`, one of its preopens.
  sanity("saves") do
    dir = System.data_directory
    raise "data_directory is not a directory: #{dir}" unless File.directory?(dir)
    game = [".", "/game"].find { |root| File.file?(File.join(root, "Game.ini")) }
    raise "cannot find the game folder (tried '.', '/game')" unless game
    before = Dir.children(game).sort
    names = ["Game.rxdata", "File A.rxdata", "Auto 1.rxdata", "Backup000.rxdata"]
    names.each { |n| File.open(File.join(dir, n), "wb") { |f| f.write("PAYLOAD") } }
    missing = names.reject { |n| File.file?(File.join(dir, n)) }
    raise "not written: #{missing.join(', ')}" unless missing.empty?
    # The directory itself, with a bare name concatenated onto it: Infinite
    # Fusion's `PokemonLoadScreen#copyKeybindings` copies `Data/keybindings.mkxp1`
    # to `System.data_directory + 'keybindings.mkxp1'`. One trailing separator
    # is the whole difference between a file in the directory and one beside it
    # (`/savekeybindings.mkxp1`, `No such file or directory @ rb_sysopen`).
    keybindings = dir + "keybindings.mkxp1"
    File.open(keybindings, "wb") { |f| f.write("KEYBINDINGS") }
    raise "data_directory has no separator: #{dir}" unless
      File.file?(keybindings) && File.binread(keybindings) == "KEYBINDINGS"
    File.delete(keybindings)
    leaked = (Dir.children(game).sort - before) & names
    raise "written into the game folder: #{leaked.join(', ')}" unless leaked.empty?
    System.puts("SANITY: INFO saves dir=#{dir} game=#{game}")
  end

  # A sprite's source rectangle: `bitmap=` makes it the whole bitmap (as mkxp
  # does), `src_rect=` copies the argument's values into the sprite's own Rect
  # object — the object the getter returns, which a script mutates in place —
  # and does not adopt the argument. Infinite Fusion's own map renderer sets it
  # both ways, and a `src_rect=` that copies nothing leaves every tile drawing
  # its whole tileset.
  sanity("sprite_src_rect") do
    bitmap = Bitmap.new(64, 48)
    sprite = Sprite.new
    sprite.bitmap = bitmap
    whole = sprite.src_rect
    raise "bitmap= left the source rect at #{[whole.x, whole.y, whole.width, whole.height].inspect}" unless
      [whole.x, whole.y, whole.width, whole.height] == [0, 0, 64, 48]
    given = Rect.new(8, 4, 16, 24)
    sprite.src_rect = given
    got = sprite.src_rect
    raise "src_rect= did not copy: #{[got.x, got.y, got.width, got.height].inspect}" unless
      [got.x, got.y, got.width, got.height] == [8, 4, 16, 24]
    raise "src_rect= replaced the sprite's Rect object" unless got.equal?(whole)
    raise "src_rect= changed the argument" unless
      [given.x, given.y, given.width, given.height] == [8, 4, 16, 24]
    # Mutating the object reaches the sprite, which is how the map renderer
    # moves a tile to its place in the wrapped tileset.
    got.x = 24
    raise "a mutated source rect was not the sprite's" unless sprite.src_rect.x == 24
    sprite.dispose
    bitmap.dispose
  end

  # What the screen is made of, one kind of object at a time, held long
  # enough for the renderer's shadow (SUSANOO_RENDER=shadow) to compare a few
  # frames of each with the engine's own. Every scene logs its name first, so a
  # difference in the shadow's log falls under the scene that caused it.
  sanity("render") do
    pattern = Bitmap.new(64, 48)
    8.times do |i|
      6.times do |j|
        pattern.fill_rect(i * 8, j * 8, 8, 8,
          Color.new(i * 32, j * 40, 255 - i * 24, j == 5 ? 128 : 255))
      end
    end
    pattern.fill_rect(0, 0, 4, 4, Color.new(255, 255, 255))
    $sanity_label.bitmap.clear
    scene = lambda do |name, frames = 30, &build|
      System.puts("SANITY: INFO render scene #{name}")
      objects = build.call
      wait(frames)
      golden("xp", name)
      Array(objects).each(&:dispose)
    end

    scene.call("sprite") do
      a = Sprite.new; a.bitmap = pattern; a.x = 20; a.y = 100
      b = Sprite.new; b.bitmap = pattern; b.x = 120; b.y = 100; b.zoom_x = 2.0; b.zoom_y = 1.5
      c = Sprite.new; c.bitmap = pattern; c.x = 320; c.y = 140; c.ox = 32; c.oy = 24; c.angle = 30
      d = Sprite.new; d.bitmap = pattern; d.x = 420; d.y = 100; d.mirror = true; d.opacity = 128
      e = Sprite.new; e.bitmap = pattern; e.x = 500; e.y = 100; e.src_rect.set(8, 8, 32, 24)
      f = Sprite.new; f.bitmap = pattern; f.x = 40; f.y = 120; f.blend_type = 1
      g = Sprite.new; g.bitmap = pattern; g.x = 140; g.y = 130; g.blend_type = 2
      [a, b, c, d, e, f, g]
    end
    scene.call("sprite_effects") do
      a = Sprite.new; a.bitmap = pattern; a.x = 20; a.y = 100; a.color = Color.new(255, 0, 0, 128)
      b = Sprite.new; b.bitmap = pattern; b.x = 120; b.y = 100; b.tone = Tone.new(-60, 40, 80, 128)
      c = Sprite.new; c.bitmap = pattern; c.x = 220; c.y = 100; c.bush_depth = 20
      d = Sprite.new; d.bitmap = pattern; d.x = 320; d.y = 100; d.flash(Color.new(255, 255, 0, 200), 60)
      [a, b, c, d]
    end
    scene.call("viewport") do
      # Born elsewhere, drawn there once, then moved through its Rect object:
      # the golden is only right if a rect changed between frames reaches the
      # viewport (Rect#set on the object Viewport#rect returns).
      v = Viewport.new(300, 300, 50, 40); v.ox = 10; v.oy = 5
      a = Sprite.new(v); a.bitmap = pattern; a.x = -20; a.y = -10
      b = Sprite.new(v); b.bitmap = pattern; b.x = 170; b.y = 90
      wait(2)
      v.rect.set(100, 80, 200, 120)
      [a, b, v]
    end
    scene.call("viewport_effects") do
      v1 = Viewport.new(0, 80, 320, 200); v1.tone = Tone.new(40, -40, 0, 0)
      v2 = Viewport.new(320, 80, 320, 200); v2.tone = Tone.new(0, 0, 0, 255)
      v3 = Viewport.new(0, 300, 640, 120); v3.color = Color.new(0, 0, 255, 100)
      objs = [v1, v2, v3].map { |v| s = Sprite.new(v); s.bitmap = pattern; s.zoom_x = 4; s.zoom_y = 3; s }
      objs + [v1, v2, v3]
    end
    scene.call("plane") do
      pl = Plane.new; pl.bitmap = pattern; pl.ox = 13; pl.oy = 7; pl.opacity = 200
      v = Viewport.new(320, 240, 300, 200)
      p2 = Plane.new(v); p2.bitmap = pattern; p2.zoom_x = 2.0; p2.tone = Tone.new(50, 0, -50, 0)
      [pl, p2, v]
    end
    scene.call("window") do
      skin = Bitmap.new(192, 128)
      skin.fill_rect(0, 0, 128, 128, Color.new(40, 60, 120))
      skin.fill_rect(128, 0, 64, 64, Color.new(220, 220, 220))
      skin.fill_rect(144, 16, 32, 32, Color.new(0, 0, 0, 0))
      skin.fill_rect(128, 64, 32, 32, Color.new(255, 200, 0, 160))
      skin.fill_rect(160, 64, 32, 32, Color.new(255, 0, 0))
      w = Window.new; w.windowskin = skin; w.x = 40; w.y = 100; w.width = 300; w.height = 160
      w.contents = Bitmap.new(268, 128); w.contents.draw_text(0, 0, 260, 32, "Window", 0)
      w.cursor_rect.set(0, 40, 120, 32); w.active = false
      w2 = Window.new; w2.windowskin = skin; w2.x = 360; w2.y = 100; w2.width = 200; w2.height = 120
      w2.opacity = 160; w2.back_opacity = 100
      [w, w2, skin]
    end
    # The same map twice: once with a tileset that fits in one texture, once
    # with one taller than any texture (a "mega surface", which the engine
    # keeps in memory and the renderer fills into the atlas row by row). The
    # two must come out pixel for pixel the same.
    # `far_row` is the tileset tile row the upper map layer draws from; a
    # tileset whose rows are far apart makes the atlas fold them into
    # different lanes.
    build_tilemap = lambda do |tiles, far_row = 0|
      tm = Tilemap.new; tm.tileset = tiles
      data = Table.new(25, 20, 3)
      upper = 384 + 8 * far_row + 1
      25.times { |x| 20.times { |y| data[x, y, 0] = 384 + (x + y) % 8; data[x, y, 1] = (x % 5 == 0) ? upper : 0 } }
      tm.map_data = data
      tm.priorities = Table.new(400)
      # Autotiles: a full one (96x128) and a small animated one (4 frames of 32x32).
      full = Bitmap.new(96, 128)
      12.times { |i| full.fill_rect((i % 3) * 32, (i / 3) * 32, 32, 32, Color.new(40 + i * 15, 200 - i * 10, 90)) }
      full.fill_rect(40, 40, 16, 48, Color.new(255, 255, 255, 160))
      small = Bitmap.new(128, 32)
      4.times { |i| small.fill_rect(i * 32, 0, 32, 32, Color.new(255, i * 60, 0)) }
      tm.autotiles[0] = full
      tm.autotiles[1] = small
      10.times do |i|
        data[i + 3, 8, 0] = 48 + i * 4
        data[i + 3, 10, 0] = 96 + i
      end
      tm.map_data = data
      tm.ox = 8; tm.oy = 4
      flash = Table.new(25, 20)
      6.times { |i| flash[i + 2, 3] = 0x0F00 | (i * 0x22) }
      tm.flash_data = flash
      [tm, full, small]
    end
    paint_tileset = lambda do |tiles|
      16.times { |i| 2.times { |j| tiles.fill_rect(i * 16, j * 32, 16, 32, Color.new(i * 16, 128 + j * 60, 200 - i * 8)) } }
      tiles.fill_rect(32, 0, 32, 32, Color.new(0, 0, 0, 0))
      tiles.fill_rect(40, 8, 16, 16, Color.new(255, 255, 255))
    end
    scene.call("tilemap") do
      # The tileset is attached blank, drawn from for two frames, and only
      # then painted: the golden is only right if pixels changed on an
      # attached bitmap reach the atlas (Bitmap#fill_rect after
      # Tilemap#tileset=).
      tiles = Bitmap.new(256, 64)
      built = build_tilemap.call(tiles)
      wait(2)
      paint_tileset.call(tiles)
      built + [tiles]
    end
    scene.call("tilemap_mega") do
      # Taller than any texture: the engine keeps it in memory and the
      # renderer fills the atlas from its rows. The same pixels sit at the
      # top and at the bottom, the map draws from both, and the picture must
      # come out the same as the scene above.
      rows = 20000
      # The engine clamps the tileset to whole tiles, so the last row the
      # atlas holds is the one before the leftover.
      far_row = (rows - rows % 32) / 32 - 1
      tiles = Bitmap.new(256, rows)
      paint_tileset.call(tiles)
      far = far_row * 32
      16.times { |i| tiles.fill_rect(i * 16, far, 16, 32, Color.new(i * 16, 128, 200 - i * 8)) }
      tiles.fill_rect(32, far, 32, 32, Color.new(0, 0, 0, 0))
      tiles.fill_rect(40, far + 8, 16, 16, Color.new(255, 255, 255))
      build_tilemap.call(tiles, far_row) + [tiles]
    end
    # Infinite Fusion 6.9.2 does not use RGSS's Tilemap at all: its own
    # renderer (Data/Scripts/006_Map renderer) copies a tileset taller than one
    # texture into a wrapped bitmap of `256 * columns` by `Bitmap.max_size`
    # with one `Bitmap#blt` per column (TilesetWrapper.wrapTileset), and draws
    # every tile as a sprite whose src_rect `getWrappedRect` moves into the
    # tile's column. This scene does the same to the generated WrapProbe
    # tileset, checks that every sampled tile is the tile whose colour it
    # carries, and draws the sample, so both the copy out of the mega bitmap
    # and the sprite sampling of the wrapped one are covered.
    scene.call("if_wrapped_tileset") do
      source = Bitmap.new("Graphics/Tilesets/WrapProbe")
      raise "the probe tileset is not a mega bitmap" unless source.mega?
      max_tex = (Bitmap.max_size / 1024) * 1024
      tile_columns = (source.height / max_tex.to_f).ceil
      System.puts("SANITY: INFO wrap probe size=#{source.width}x#{source.height} " \
                  "max_size=#{Bitmap.max_size} columns=#{tile_columns}")
      wrapped = Bitmap.new(source.width * tile_columns, max_tex)
      remainder = source.height % max_tex
      remainder = max_tex if remainder == 0
      tile_columns.times do |column|
        rows = (column + 1 == tile_columns) ? remainder : max_tex
        wrapped.blt(column * source.width, 0, source, Rect.new(0, column * max_tex, source.width, rows))
      end
      # getWrappedRect, as the game's renderer asks for a tile's place.
      place = lambda do |rect|
        column = (rect.y / max_tex.to_f).floor
        Rect.new(column * source.width + rect.x.clamp(0, source.width),
                 rect.y % max_tex, rect.width, rect.height)
      end
      colour_of = lambda do |bitmap, x, y|
        c = bitmap.get_pixel(x, y)
        [c.red, c.green, c.blue].map(&:to_i)
      end
      tile_rows = source.height / 32
      # Tiles from the start, the middle and the end of every wrapped column:
      # a copy that ignores a column's source rows, or one that is off by a
      # column, puts a different colour there.
      samples = []
      seen = {}
      tile_columns.times do |column|
        base = (column * tile_rows) / tile_columns
        rows_in_column = ((column + 1 == tile_columns) ? tile_rows : (base + tile_rows / tile_columns)) - base
        [0, 1, 2, 31, 32, 33, 255, 256, 257, rows_in_column / 2, rows_in_column - 2, rows_in_column - 1].each do |offset|
          row = base + offset
          next if row < 0 || row >= tile_rows
          col = (row + column * 3) % 8
          next if seen[[row, col]]
          seen[[row, col]] = true
          samples << [row, col]
        end
      end
      mismatched = []
      samples.each do |row, col|
        want = colour_of.call(source, col * 32 + 16, row * 32 + 16)
        rect = place.call(Rect.new(col * 32, row * 32, 32, 32))
        have = colour_of.call(wrapped, rect.x + 16, rect.y + 16)
        mismatched << "tile #{row},#{col} want #{want.inspect} have #{have.inspect}" if have != want
        # The corner mark: white at the tile's own top-left.
        mark = colour_of.call(source, col * 32 + 2, row * 32 + 2)
        mark_have = colour_of.call(wrapped, rect.x + 2, rect.y + 2)
        mismatched << "tile #{row},#{col} mark want #{mark.inspect} have #{mark_have.inspect}" if mark_have != mark
      end
      System.puts("SANITY: INFO wrap probe sampled=#{samples.length} mismatched=#{mismatched.length}") if mismatched.empty?
      raise "wrapped tiles: #{mismatched.first(4).join('; ')}" unless mismatched.empty?
      # A screen of them, the way a map layer looks: every cell one sampled
      # tile, so the golden covers the whole screen and any source rectangle
      # that is not the tile it was given stands out.
      drawn = []
      12.times do |row|
        20.times do |column|
          sample_row, sample_column = samples[(column + row * 7) % samples.length]
          sprite = Sprite.new
          sprite.bitmap = wrapped
          sprite.src_rect = place.call(Rect.new(sample_column * 32, sample_row * 32, 32, 32))
          sprite.x = column * 32
          sprite.y = row * 32
          drawn << sprite
        end
      end
      drawn + [source, wrapped]
    end
    # Text drawing is the last big piece of the engine's C++ (Bitmap#draw_text
    # and the Font object), so it gets a golden of its own: sizes, colours,
    # bold/italic, outline, shadow, alignment and squeezing a text into a
    # rectangle narrower than it.
    scene.call("text") do
      canvas = Bitmap.new(640, 480)
      canvas.fill_rect(0, 0, 640, 480, Color.new(24, 24, 32))
      font = Font.new(["Arial"], 24)
      canvas.font = font
      canvas.font.color = Color.new(255, 255, 255)
      canvas.draw_text(8, 6, 620, 30, "Susanoo 0123 abcXYZ -/+", 0)
      canvas.draw_text(8, 38, 620, 30, "left aligned", 0)
      canvas.draw_text(8, 70, 620, 30, "centred", 1)
      canvas.draw_text(8, 102, 620, 30, "right aligned", 2)

      font.size = 14
      canvas.font.color = Color.new(255, 220, 0)
      canvas.draw_text(8, 140, 200, 18, "14 px, yellow", 0)
      canvas.font.bold = true
      canvas.draw_text(8, 162, 200, 18, "bold", 0)
      canvas.font.bold = false
      canvas.font.italic = true
      canvas.draw_text(8, 184, 200, 18, "italic", 0)
      canvas.font.italic = false

      # RGSS1's Font has no shadow, outline or out_color (those come with
      # RGSS2 and 3); the VX test game draws them.
      font.size = 30
      canvas.font.color = Color.new(180, 230, 255)
      canvas.draw_text(8, 210, 300, 36, "30 px light blue", 0)
      canvas.font.color = Color.new(255, 120, 120)
      canvas.draw_text(8, 250, 300, 36, "30 px salmon", 0)

      # A rectangle narrower than the text: RGSS squeezes it in.
      font.size = 20
      canvas.font.color = Color.new(255, 255, 255)
      canvas.draw_text(320, 140, 120, 24, "squeezed into 120 px", 0)
      canvas.draw_text(320, 170, 100, 24, "squeezed more", 0)
      canvas.draw_text(320, 200, 60, 24, "tiny", 0)

      # The class defaults, and a bitmap keeping its own font.
      canvas.font = Font.new(["Arial"], 18)
      canvas.font.color = Color.new(120, 255, 120)
      canvas.draw_text(320, 250, 300, 22, "own font on the canvas", 0)
      w = Sprite.new; w.bitmap = canvas; w.x = 0; w.y = 0
      canvas.text_size("measured")
      [canvas, w]
    end
    scene.call("bitmap_ops") do
      canvas = Bitmap.new(320, 200)
      canvas.fill_rect(0, 0, 320, 200, Color.new(20, 40, 60, 255))
      canvas.clear_rect(10, 10, 60, 40)
      canvas.blt(0, 0, pattern, pattern.rect)                  # onto cleared and filled
      canvas.blt(80, 0, pattern, pattern.rect, 128)            # half opacity
      canvas.blt(160, 0, pattern, Rect.new(8, 8, 40, 30))      # part of the source
      canvas.stretch_blt(Rect.new(0, 60, 150, 100), pattern, pattern.rect)
      canvas.stretch_blt(Rect.new(160, 60, 150, 100), pattern, pattern.rect, 200)
      canvas.fill_rect(280, 10, 30, 30, Color.new(255, 0, 0, 100))
      canvas.blt(270, 20, pattern, pattern.rect, 255)          # onto a translucent fill
      fresh = Bitmap.new(100, 60)                              # an untouched bitmap
      fresh.blt(10, 10, pattern, pattern.rect)
      canvas.blt(200, 160, fresh, fresh.rect)
      canvas.clear_rect(300, 180, 40, 40)                      # reaches past the edge
      canvas.gradient_fill_rect(0, 170, 150, 30, Color.new(255, 0, 0), Color.new(0, 0, 255, 128))
      canvas.gradient_fill_rect(160, 170, 30, 30, Color.new(0, 255, 0), Color.new(0, 0, 0), true)
      20.times { |i| canvas.set_pixel(200 + i, 175 + i % 3, Color.new(i * 12, 255 - i * 12, 99, 200)) }
      s = Sprite.new; s.bitmap = canvas; s.x = 20; s.y = 100
      copy = canvas.clone; copy.fill_rect(0, 0, 20, 20, Color.new(0, 255, 0))
      c = Sprite.new; c.bitmap = copy; c.x = 340; c.y = 300; c.zoom_x = 0.5; c.zoom_y = 0.5
      snap = Graphics.snap_to_bitmap
      d = Sprite.new; d.bitmap = snap; d.x = 500; d.y = 300; d.zoom_x = 0.2; d.zoom_y = 0.2
      hued = Bitmap.new(64, 48); hued.blt(0, 0, pattern, pattern.rect); hued.hue_change(120)
      blurred = Bitmap.new(64, 48); blurred.blt(0, 0, pattern, pattern.rect); blurred.blur
      h = Sprite.new; h.bitmap = hued; h.x = 360; h.y = 100
      b = Sprite.new; b.bitmap = blurred; b.x = 440; b.y = 100
      # The rare effects: radial_blur on the host GPU, kgl* and a self-blit.
      made = lambda { x = Bitmap.new(64, 48); x.blt(0, 0, pattern, pattern.rect); x }
      radial = made.call; radial.radial_blur(30, 6)
      inverted = made.call; inverted._kgl_invert
      compressed = made.call; compressed._kgl_compress_alpha
      shadowed = made.call; shadowed._kgl_shadow_shader_h(10, 50, 5, true)
      shadowed._kgl_shadow_shader_v(5, 40, 8, false, true)
      subtracted = made.call; subtracted._kgl_subtract_rect(4, 4, pattern, Rect.new(0, 0, 32, 24), 200)
      selfie = made.call; selfie.blt(10, 8, selfie, Rect.new(0, 0, 40, 30))
      selfie.stretch_blt(Rect.new(0, 0, 20, 15), selfie, selfie.rect)
      extra = [radial, inverted, compressed, shadowed, subtracted, selfie]
      shown = extra.each_with_index.map do |bmp, i|
        sp = Sprite.new; sp.bitmap = bmp; sp.x = 20 + i * 80; sp.y = 400; sp
      end
      [s, h, b, c, d, canvas, fresh, hued, blurred, copy, snap] + extra + shown
    end
    scene.call("sprite_wave") do
      a = Sprite.new; a.bitmap = pattern; a.x = 100; a.y = 120; a.zoom_x = 3; a.zoom_y = 3
      a.wave_amp = 8; a.wave_length = 60; a.wave_speed = 0; a.wave_phase = 30
      b = Sprite.new; b.bitmap = pattern; b.x = 420; b.y = 160; b.ox = 32; b.oy = 24
      b.zoom_x = 2; b.zoom_y = 2; b.angle = 20; b.mirror = true; b.wave_amp = 6; b.wave_length = 40
      b.wave_speed = 0
      [a, b]
    end
    # Graphics.transition: the frozen scene fades into the new one, plainly
    # and through a transition map.
    ["", "Graphics/Transitions/ramp"].each do |map|
      System.puts("SANITY: INFO render scene transition#{map.empty? ? '' : '_map'}")
      a = Sprite.new; a.bitmap = pattern; a.zoom_x = 10; a.zoom_y = 10
      wait(2)
      Graphics.freeze
      a.dispose
      b = Plane.new; b.bitmap = pattern; b.tone = Tone.new(0, 0, 0, 255)
      Graphics.transition(40, map, 40)
      wait(5)
      b.dispose
    end
    $sanity_label.bitmap.clear
  end

  # Graphics' frame clock, brightness and fades (Rust): the facade must show
  # exactly the values the host computes, and fades must reach their ends.
  sanity("graphics") do
    Graphics.brightness = 128
    raise "brightness #{Graphics.brightness}" unless Graphics.brightness == 128
    Graphics.brightness = 255
    Graphics.fadeout(8)
    raise "fadeout left #{Graphics.brightness}" unless Graphics.brightness == 0
    Graphics.fadein(8)
    raise "fadein left #{Graphics.brightness}" unless Graphics.brightness == 255
    before = Graphics.frame_count
    wait(4)
    raise "frame_count did not advance" unless Graphics.frame_count >= before + 4
    raise "delta is negative" if Graphics.delta < 0
    raise "average frame rate #{Graphics.average_frame_rate}" unless Graphics.average_frame_rate > 1
    Graphics.frame_reset
  end

  sanity("csv") do
    rows = System.parse_csv("a,b\n1,\"2,3\"\n")
    raise "plain table #{rows.inspect}" unless rows == [["a", "b"], ["1", "2,3"]]
    rows = System.parse_csv("\"first\nline\",x\n\"a\"\"b\",\n")
    raise "quoted table #{rows.inspect}" unless rows == [["first\nline", "x"], ["a\"b", ""]]
    rows = System.parse_csv("only\n")
    raise "single cell #{rows.inspect}" unless rows == [["only"]]
    begin
      System.parse_csv("a,b\nc\n")
      raise "a short row was accepted"
    rescue MKXPError
      # The host refuses a row with fewer columns than the first one.
    end
    # A NUL ends the table, as the C string the engine used to build did.
    raise "a NUL did not end the table" unless System.parse_csv("a\0b,c\n") == [["a"]]
  end

  sanity("json") do
    # The merged configuration, read through the host's JSON5.
    config = CFG.to_hash
    raise "CFG is not a Hash" unless config.is_a?(Hash)
    raise "rgssVersion #{config["rgssVersion"].inspect}" unless config["rgssVersion"].is_a?(Numeric)
    names = config["bindingNames"]
    raise "bindingNames is not a Hash" unless names.is_a?(Hash)
    raise "no binding names" unless names["a"].is_a?(String)
    raise "CFG[] did not read rgssVersion" unless CFG["rgssVersion"] == config["rgssVersion"]
    raise "unknown setting #{CFG["susanooNothing"].inspect}" unless CFG["susanooNothing"].nil?
    CFG["susanooProbe"] = { "n" => 1.5, "s" => "x", "a" => [1, 2] }
    raise "CFG[]= did not stick" unless CFG["susanooProbe"]["a"] == [1, 2]
  end

  sanity("input") do
    $sanity_label.bitmap.clear
    $sanity_label.bitmap.draw_text(0, 0, 300, 48, "Press Enter", 0)
    deadline = Graphics.frame_rate * 10
    pressed = false
    deadline.times do
      Graphics.update
      Input.update
      if Input.trigger?(Input::C); pressed = true; break; end
    end
    System.puts("SANITY: OK input #{pressed ? 'pressed' : 'timeout'}")
  end
rescue => e
  $sanity_fail += 1
  System.puts("SANITY: FAIL #{$sanity_step} #{e.class}: #{e.message}")
ensure
  System.puts("SANITY: DONE #{$sanity_ok} ok, #{$sanity_fail} failed")
  wait(Graphics.frame_rate * 2) rescue nil
  exit
end
