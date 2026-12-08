# sentinel: RUNNER: end tilemap
# What an RGSS1 `Tilemap` puts on the screen: its ground, its autotiles, the z
# layers a priority makes, the flashing tiles and the effects, as pixels a
# script can read back.
#
# This case is the referee of the wave that moves a Tilemap's own references and
# the gathering of its per-layer frame into Rust (docs/cpp-free.md, "What is
# left", step 2): the tileset, the seven autotiles, the map, the priorities and
# the flash data it points at, the prepared state (which bitmap changed, which
# one was disposed) and the frame the atlas and the quads are built from are the
# host's. The dump below was taken with the C++ facade still gathering the frame,
# so a change in it is a change in behaviour, not in implementation.
#
# The frame is read with Graphics.snap_to_bitmap, which draws the screen's own
# scene and hands the pixels back (`sprites.rb` and `windows.rb` do the same).
# The screen is opaque black where nothing was drawn.
#
# Facts recorded here:
#   tilemap.plain       the tileset's tiles land at 32 px steps over the screen
#   tilemap.tile_rows   the map's z is the map's own layer; a cell written after
#                       the first frame is drawn where it was written
#   tilemap.autotile    an autotile's 48 patterns are four quarter tiles of the
#                       96x128 image, at half-tile offsets
#   tilemap.autotile_animated  a 32x32-frame autotile steps through its frames
#                       on Tilemap#update, 15 updates to a frame
#   tilemap.priority    a priority moves a tile to a z layer that interleaves
#                       with sprites: a sprite at a smaller z is under it, one
#                       at a larger z covers it
#   tilemap.flash       flash_data draws an additive colour over the tile, and
#                       its pulse follows Tilemap#update
#   tilemap.ox_oy       ox/oy scroll the map inside the screen
#   tilemap.opacity     opacity < 255 fades the tiles towards the black screen
#   tilemap.color_tone  colour and tone reach the tiles' quads
#   tilemap.blend       blend_type 1 adds, 2 subtracts, anything else is normal
#   tilemap.tileset_live  painting into an attached tileset changes the picture
#   tilemap.tileset_replaced  replacing the tileset rebuilds the atlas
#   tilemap.tileset_disposed  a disposed tileset leaves the map blank from the
#                       next frame on
#   tilemap.autotile_disposed  the same for one autotile: the rest of the map
#                       stays drawn
#   tilemap.gone        a hidden or disposed tilemap draws nothing
#   tilemap.viewport    a tilemap inside a viewport is offset and clipped by it
CASE = {
  "sections" => [
    [1, "Tilemap", <<~'RUBY']
      def show(label, value); System.puts("RUNNER: #{label} #{value.inspect}"); end
      def px(frame, x, y)
        c = frame.get_pixel(x, y)
        [c.red, c.green, c.blue, c.alpha].map { |v| v.round }
      end
      # The pixels at the points, from one frame of the current scene.
      def sample(*points)
        frame = Graphics.snap_to_bitmap
        found = points.map { |x, y| px(frame, x, y) }
        frame.dispose
        found
      end
      # The pixels at the points; the block's objects are disposed with the
      # frame so that the next fact starts on an empty scene.
      def look(*points, &build)
        objects = Array(build.call)
        found = sample(*points)
        objects.each { |o| o.dispose rescue nil }
        found
      end

      # A 256x32 tileset: eight 32x32 tiles, one colour each, with a black 2x2
      # marker in the top-left corner of every tile so a shifted tile shows.
      TILES = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0],
               [255, 0, 255], [0, 255, 255], [255, 255, 255], [128, 128, 128]]
      def tileset
        b = Bitmap.new(256, 32)
        TILES.each_with_index do |c, i|
          b.fill_rect(i * 32, 0, 32, 32, Color.new(*c, 255))
          b.fill_rect(i * 32, 0, 2, 2, Color.new(0, 0, 0, 255))
        end
        b
      end

      # A 96x128 autotile image: grey, with the four 16x16 quarters of its
      # middle-left cell (32,64) red, green, blue and yellow, which is what
      # pattern 0 samples.
      def autotile
        b = Bitmap.new(96, 128)
        b.fill_rect(0, 0, 96, 128, Color.new(16, 16, 16, 255))
        b.fill_rect(32, 64, 16, 16, Color.new(255, 0, 0, 255))
        b.fill_rect(48, 64, 16, 16, Color.new(0, 255, 0, 255))
        b.fill_rect(32, 80, 16, 16, Color.new(0, 0, 255, 255))
        b.fill_rect(48, 80, 16, 16, Color.new(255, 255, 0, 255))
        b
      end

      # A 128x32 autotile of four 32x32 frames, one colour each, which the
      # engine plays one per 15 Tilemap#updates.
      def animated_autotile
        b = Bitmap.new(128, 32)
        [[64, 64, 64], [192, 64, 64], [64, 192, 64], [64, 64, 192]].each_with_index do |c, i|
          b.fill_rect(i * 32, 0, 32, 32, Color.new(*c, 255))
        end
        b
      end

      # The map: 21x16 cells of one tileset tile (384 is the first one).
      def map_data(tile = 384)
        t = Table.new(21, 16, 1)
        16.times { |y| 21.times { |x| t[x, y, 0] = tile } }
        t
      end

      def tilemap(tile = 384)
        t = Tilemap.new
        t.tileset = tileset
        t.map_data = map_data(tile)
        t.priorities = Table.new(400, 1, 1)
        t
      end

      # The first tileset tile over the whole screen, at 32 px steps, with the
      # marker in every tile's corner and black outside the screen's last pixel.
      plain = tilemap
      first = [plain.tileset.equal?(plain.tileset), plain.map_data.equal?(plain.map_data)]
      show("tilemap.plain", [first, look([0, 0], [16, 16], [31, 31], [32, 16],
                                        [33, 17], [13, 5], [639, 479],
                                        [639, 479]) { [plain] }])

      # A map of one cell per tileset tile in the second row; the third tile is
      # blue. Then a write after the first frame draws where it was written.
      written = tilemap
      written.map_data[5, 5, 0] = 386
      shown = sample([5 * 32 + 16, 5 * 32 + 16])
      written.map_data[5, 5, 0] = 384
      after = sample([5 * 32 + 16, 5 * 32 + 16])
      written.map_data[6, 0, 0] = 0
      blank = sample([6 * 32 + 16, 16])
      written.dispose
      show("tilemap.tile_rows", [shown, after, blank])

      # Pattern 0 of autotile 0: four quarter tiles of the image's (32,64) cell.
      autotiled = tilemap
      autotiled.map_data = map_data(48)
      autotiled.autotiles[0] = autotile
      show("tilemap.autotile", look([0, 0], [8, 8], [24, 8], [8, 24], [24, 24],
                                    [64, 64], [72, 72], [88, 72],
                                    [72, 88], [88, 88]) { [autotiled] })

      # A 32x32-frame autotile plays one frame per 15 updates.
      playing = tilemap
      playing.map_data[1, 1, 0] = 48
      playing.autotiles[0] = animated_autotile
      frames = (0..2).map do |step|
        15.times { playing.update } if step == 1
        15.times { playing.update } if step == 2
        sample([1 * 32 + 16, 1 * 32 + 16]).first
      end
      playing.dispose
      show("tilemap.autotile_animated", frames)

      # Priority 1 moves a tileset tile to layer 6 of row 5, z 224; sprites of
      # z 100 and z 300 sit under and over it.
      layered = tilemap
      layered.priorities[385, 0, 0] = 1
      layered.map_data[4, 5, 0] = 385
      white = Bitmap.new(32, 32)
      white.fill_rect(0, 0, 32, 32, Color.new(255, 255, 255, 255))
      under = Sprite.new
      under.bitmap = white
      under.x = 128
      under.y = 160
      under.z = 100
      over = Sprite.new
      over.bitmap = white
      over.x = 160
      over.y = 160
      over.z = 300
      show("tilemap.priority", look([4 * 32 + 16, 5 * 32 + 16],
                                    [5 * 32 + 16, 5 * 32 + 16]) { [layered, under, over] })

      # A ground tile stays under a sprite of any z; a floor tile of the map's
      # own second layer does not exist in RGSS1.
      ground = tilemap
      ground.map_data[2, 2, 0] = 386
      patch = Sprite.new
      patch.bitmap = white
      patch.x = 64
      patch.y = 64
      patch.z = 0
      show("tilemap.ground_z", look([80, 80]) { [ground, patch] })

      # flash_data: 0x0F00 is red at full strength; the pulse is a fade in and
      # out of 32 steps, the first 0x3C/255.
      flashing = tilemap(386)
      flashing.flash_data = Table.new(21, 16, 1)
      flashing.flash_data[3, 3, 0] = 0x0F00
      pulse = (0..2).map do |step|
        4.times { flashing.update } if step == 1
        8.times { flashing.update } if step == 2
        sample([3 * 32 + 16, 3 * 32 + 16]).first
      end
      unflashed = sample([2 * 32 + 16, 2 * 32 + 16]).first
      flashing.dispose
      show("tilemap.flash", [pulse, unflashed])

      # ox/oy scroll the map; the pixels move the other way.
      scrolled = tilemap
      scrolled.ox = 16
      scrolled.oy = 16
      show("tilemap.ox_oy", look([0, 0], [15, 15], [16, 16], [2, 2]) { [scrolled] })

      # Opacity fades the tiles towards the black screen.
      faded = tilemap
      faded.opacity = 128
      show("tilemap.opacity", look([16, 16], [0, 0]) { [faded] })

      # Colour and tone reach the tiles: a blue colour and a red tone.
      colour = look([16, 16]) do
        t = tilemap
        t.color = Color.new(0, 0, 255, 255)
        [t]
      end
      toning = look([16, 16]) do
        t = tilemap
        t.tone = Tone.new(255, 0, 0, 0)
        [t]
      end
      show("tilemap.color_tone", [colour, toning])

      # blend_type: with the screen black, an addition brightens and a
      # subtraction darkens; anything else is normal. One tilemap at a time:
      # two of the same z would draw over each other.
      added = look([16, 16]) do
        t = tilemap
        t.blend_type = 1
        [t]
      end
      subtracted = look([16, 16]) do
        t = tilemap(386)
        t.blend_type = 2
        [t]
      end
      normal = look([16, 16]) do
        t = tilemap
        t.blend_type = 99
        [t]
      end
      show("tilemap.blend", [added, subtracted, normal])

      # The pixels are read from the tileset every frame: painting into it after
      # a frame changes the picture (the bitmap's own change counter).
      live = tilemap
      live_tiles = live.tileset
      shown = sample([16, 16]).first
      live_tiles.fill_rect(0, 0, 256, 32, Color.new(0, 128, 0, 255))
      painted = sample([16, 16]).first
      live.dispose
      show("tilemap.tileset_live", [shown, painted])

      # Replacing the tileset (and the map) rebuilds the atlas.
      replaced = tilemap
      before = sample([16, 16]).first
      other = tileset
      other.fill_rect(0, 0, 256, 32, Color.new(64, 64, 192, 255))
      other.fill_rect(32, 0, 32, 32, Color.new(64, 192, 64, 255))
      other.fill_rect(64, 0, 32, 32, Color.new(192, 64, 64, 255))
      replaced.tileset = other
      after = sample([16, 16]).first
      replaced.map_data = map_data(386)
      remapped = sample([16, 16]).first
      replaced.dispose
      show("tilemap.tileset_replaced", [before, after, remapped])

      # A disposed tileset is let go: the next frame's prepare drops it and the
      # map draws nothing (the tileset reader is the Ruby instance variable, so
      # it still answers the object the script assigned).
      orphan_tiles = tileset
      orphan = tilemap
      orphan.tileset = orphan_tiles
      drawn = sample([16, 16]).first
      orphan_tiles.dispose
      blank = sample([16, 16]).first
      orphan.dispose
      show("tilemap.tileset_disposed", [drawn, blank])

      # A disposed autotile is let go the same way: the atlas is rebuilt without
      # it, but the rectangle it used to occupy in the atlas keeps its last
      # pixels, so its tiles still show the old picture. That is what the C++
      # atlas did; the tileset tiles are unaffected.
      orphan_auto = autotile
      mixed = tilemap
      mixed.map_data[1, 1, 0] = 48
      mixed.autotiles[0] = orphan_auto
      drawn = sample([1 * 32 + 16, 1 * 32 + 16]).first
      drawn_elsewhere = sample([16, 16]).first
      orphan_auto.dispose
      blank = sample([1 * 32 + 16, 1 * 32 + 16]).first
      relative = sample([16, 16]).first
      mixed.dispose
      show("tilemap.autotile_disposed", [drawn, drawn_elsewhere, blank, relative])

      # A hidden tilemap and a disposed one draw nothing; a disposed one keeps
      # no picture of its own either.
      hidden = tilemap
      hidden.visible = false
      dead = tilemap
      dead.dispose
      show("tilemap.gone", look([16, 16], [0, 0]) { [hidden, dead] })

      # Inside a viewport: offset by its origin, clipped to its rectangle.
      viewport = Viewport.new(100, 50, 40, 30)
      inside = Tilemap.new(viewport)
      inside.tileset = tileset
      inside.map_data = map_data
      inside.priorities = Table.new(400, 1, 1)
      show("tilemap.viewport", look([100, 50], [100 + 16, 50 + 16],
                                    [100 + 30, 50 + 20], [99, 49],
                                    [141, 81]) { [inside, viewport] })

      System.puts("RUNNER: end tilemap")
    RUBY
  ]
}
