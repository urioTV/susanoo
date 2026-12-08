# RGSS3 (VX Ace) entry point of the Susanoo render test: the VX window and
# tilemap, which differ from XP's. Each scene is held long enough for the
# renderer's shadow (debug.susanoo.render shadow) to compare a few frames of
# it with the engine's own drawing, and logs its name first.
$sanity_ok = 0
$sanity_fail = 0

def sanity(step)
  yield
  $sanity_ok += 1
  System.puts("SANITY: OK #{step}")
rescue Exception => e
  $sanity_fail += 1
  System.puts("SANITY: FAIL #{step} #{e.class}: #{e.message}")
end

# A bitmap of square cells (8x8 by default), every cell its own colour, so any rectangle sampled
# from it shows where it came from. seed varies the palette, alpha_every
# makes every n-th cell half transparent.
def cells(w, h, seed, alpha_every = 0, size = 8)
  b = Bitmap.new(w, h)
  (w / size).times do |i|
    (h / size).times do |j|
      n = i + j * (w / size)
      a = alpha_every > 0 && n % alpha_every == 0 ? 128 : 255
      b.fill_rect(i * size, j * size, size, size,
        Color.new((i * 37 + seed * 50) % 256, (j * 53 + seed * 30) % 256, (n * 11 + seed * 70) % 256, a))
    end
  end
  b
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
  Graphics.frame_rate = 40
  sanity("boot") do
    System.puts("SANITY: INFO boot size=#{Graphics.width}x#{Graphics.height} rgss=#{RGSS_VERSION rescue '?'}")
  end

  sanity("rust_ruby") do
    raise "Susanoo.engine is #{Susanoo.engine.inspect}" unless Susanoo.engine == "rust"
  end

  sanity("render") do
    updated = []
    scene = lambda do |name, frames = 30, &build|
      System.puts("SANITY: INFO render scene #{name}")
      updated.clear
      objects = build.call
      frames.times { updated.each(&:update); Graphics.update }
      golden("vx", name)
      Array(objects).each(&:dispose)
    end

    skin = cells(128, 128, 1, 5)

    # The RGSS3 text features XP's Font lacks: a shadow, an outline with its
    # own colour, and out_color alone. The last big piece of the engine's C++
    # is Bitmap#draw_text, so it gets a golden to be compared against.
    scene.call("text") do
      w = Graphics.width
      h = Graphics.height
      canvas = Bitmap.new(w, h)
      canvas.fill_rect(0, 0, w, h, Color.new(24, 24, 32))
      font = Font.new(["Arial"], 24)
      canvas.font = font
      canvas.font.color = Color.new(255, 255, 255)
      canvas.draw_text(8, 6, w - 16, 30, "Susanoo VX 0123 abcXYZ", 0)
      canvas.draw_text(8, 38, w - 16, 30, "centred", 1)
      canvas.draw_text(8, 70, w - 16, 30, "right", 2)

      font.size = 28
      canvas.font.color = Color.new(255, 240, 160)
      canvas.font.shadow = true
      canvas.draw_text(8, 110, 300, 34, "shadowed", 0)
      canvas.font.shadow = false

      canvas.font.outline = true
      canvas.font.out_color = Color.new(0, 40, 120)
      canvas.draw_text(8, 150, 300, 34, "outlined", 0)
      canvas.font.size = 18
      canvas.draw_text(8, 190, 300, 24, "outlined, small", 0)
      canvas.font.outline = false

      # A rectangle narrower than the text: RGSS squeezes it in.
      canvas.font.size = 20
      canvas.font.color = Color.new(255, 255, 255)
      canvas.draw_text(w / 2, 110, 120, 24, "squeezed into 120 px", 0)
      canvas.draw_text(w / 2, 140, 60, 24, "tiny", 0)

      # Both at once, and the class defaults untouched.
      canvas.font.outline = true
      canvas.font.shadow = true
      canvas.draw_text(w / 2, 180, 200, 30, "outline and shadow", 0)
      canvas.font.outline = false
      canvas.font.shadow = false

      canvas.font = Font.new(["Arial"], 16)
      canvas.font.color = Color.new(140, 255, 140)
      canvas.draw_text(w / 2, 220, 200, 20, "own font on the canvas", 0)
      w = Sprite.new; w.bitmap = canvas; w.x = 0; w.y = 0
      canvas.text_size("measured")
      [canvas, w]
    end
    scene.call("window") do
      text = Bitmap.new(168, 88)
      text.fill_rect(0, 0, 168, 88, Color.new(20, 40, 60, 100))
      text.draw_text(0, 0, 168, 24, "Window VX")
      text.fill_rect(10, 40, 60, 30, Color.new(255, 200, 0))
      a = Window.new(20, 40, 200, 120)
      a.windowskin = skin; a.contents = text; a.cursor_rect.set(0, 0, 100, 24); a.active = true
      b = Window.new(240, 40, 180, 120)
      b.windowskin = skin; b.back_opacity = 128; b.tone = Tone.new(60, -30, 0, 80)
      b.opacity = 200; b.contents = cells(240, 160, 2); b.contents_opacity = 160; b.ox = 10; b.oy = 6
      c = Window.new(20, 180, 200, 140)
      c.windowskin = skin; c.pause = true; c.padding = 8; c.padding_bottom = 4
      c.contents = cells(184, 128, 3, 3)
      d = Window.new(240, 180, 180, 140)
      d.windowskin = skin; d.openness = 128
      e = Window.new(440, 40, 90, 300)
      e.windowskin = skin; e.contents = cells(58, 400, 4); e.oy = 30; e.cursor_rect.set(4, 40, 40, 32)
      updated.concat([a, b, c, d, e])
      [a, b, c, d, e]
    end

    # Tilesets, every part its own palette, ids as RPG Maker VX Ace lays them
    # out: B..E 0..1023, A5 1536+, A1 2048+, A2 2816+, A3 4352+, A4 5888+.
    sizes = [[512, 384], [512, 384], [512, 256], [512, 480], [256, 512],
             [512, 512], [512, 512], [512, 512], [512, 512]]
    sets = sizes.each_with_index.map { |(w, h), i| cells(w, h, i + 2, i >= 5 ? 4 : 0, 16) }
    map = Table.new(17, 13, 4)
    17.times do |x|
      13.times do |y|
        ground = case (x / 4 + y / 4) % 4
                 when 0 then 2048 + ((x + y) % 4) * 48 + (x * 3 + y) % 47      # A1, animated
                 when 1 then 2816 + ((x + 2 * y) % 8) * 48 + (x + y * 5) % 47  # A2
                 when 2 then 1536 + (x * 13 + y * 7) % 128                     # A5
                 else 4352 + ((x + y) % 8) * 48 + (x * 7) % 47                 # A3
                 end
        map[x, y, 0] = ground
        map[x, y, 1] = (x + y) % 5 == 0 ? 5888 + (y % 6) * 48 + x % 47 : 0     # A4
        map[x, y, 2] = (x * y) % 3 == 0 ? (x * 31 + y * 17) % 1024 : 0         # B..E
        map[x, y, 3] = (x + 3 * y) % 16                                        # shadows
      end
    end
    flags = Table.new(8192)
    64.times { |i| flags[i * 13 % 1024] = 0x10 }                                # some above the player

    tilemap = lambda do |ox, oy, flash|
      t = Tilemap.new
      9.times { |i| t.bitmaps[i] = sets[i] }
      t.map_data = map; t.flags = flags; t.ox = ox; t.oy = oy
      if flash
        f = Table.new(17, 13)
        17.times { |x| 13.times { |y| f[x, y] = (x + y) % 3 == 0 ? 0xF40 : 0 } }
        t.flash_data = f
      end
      updated << t
      t
    end
    scene.call("tilemap", 60) { tilemap.call(0, 0, false) }
    scene.call("tilemap_scroll") { tilemap.call(13, 21, false) }
    scene.call("tilemap_flash") { tilemap.call(0, 0, true) }
    sets.each(&:dispose)
  end
rescue Exception => e
  System.puts("SANITY: FAIL top #{e.class}: #{e.message}")
end
System.puts("SANITY: DONE #{$sanity_ok} ok, #{$sanity_fail} failed")
exit
