# sentinel: RUNNER: end sprites
# What a Sprite and a Plane put on the screen: their geometry, their effects and
# the order they are drawn in, as pixels a script can read back.
#
# This case is the referee of the wave that moves a Sprite's and a Plane's own
# state and their frame into Rust (docs/cpp-free.md, "What is left", step 2): the
# object's state (its bitmap, its source rectangle, its colour and tone, the
# pattern), the gathering of its frame and its quads are the host's, so every
# pixel below is a fact the C++ engine produced and a change in it is a change in
# behaviour, not in implementation.
#
# The frame is read with Graphics.snap_to_bitmap, which draws the screen's own
# scene and hands the pixels back (`bitmap.drawn` in the bitmap case reads a
# sprite the same way). The screen is opaque black where nothing was drawn.
#
# Facts recorded here:
#   sprite.plain       a bitmap's own pixel appears where the sprite stands, and
#                      the pixel to its right/below is the screen's black
#   sprite.src_rect    the source rectangle selects a part of the bitmap, and
#                      setting a bitmap resets it to the whole bitmap
#   sprite.zoom        zoom scales around the origin (ox/oy), not the corner
#   sprite.mirror      mirror flips the picture inside the same rectangle
#   sprite.opacity     an alpha of the sprite's own multiplies its pixels
#   sprite.blend       blend_type 1 adds, 2 subtracts, anything else is normal
#   sprite.color_tone  color and tone reach the shader as value/255
#   sprite.flash       a flash draws its colour over the picture
#   sprite.wave        wave_amp cuts the picture into 8-row strips
#   sprite.bush        bush_depth hides the bottom of the picture
#   sprite.z_order     z decides which sprite is drawn last (on top)
#   sprite.stamp       RGSS1 orders equal z by creation, not by y (the y order
#                      is RGSS2's and later)
#   sprite.disposed    a disposed sprite, and a sprite whose bitmap was
#                      disposed, draw nothing at all
#   sprite.viewport    an element inside a viewport is offset and clipped by it
#   plane.plain        a plane tiles its bitmap over the whole viewport
#   plane.offset_zoom  ox/oy move the tiles, zoom scales them
#   plane.effects      opacity, color, tone and blend reach the plane's quad
CASE = {
  "sections" => [
    [1, "Sprites", <<~'RUBY']
      def show(label, value); System.puts("RUNNER: #{label} #{value.inspect}"); end
      def px(frame, x, y)
        c = frame.get_pixel(x, y)
        [c.red, c.green, c.blue, c.alpha].map { |v| v.round }
      end
      # The screen this frame holds; the block's objects are disposed with it so
      # that the next fact starts on an empty scene.
      def look(*points, &build)
        objects = Array(build.call)
        frame = Graphics.snap_to_bitmap
        found = points.map { |x, y| px(frame, x, y) }
        frame.dispose
        Array(objects).each { |o| o.dispose rescue nil }
        found
      end

      # 8x8: left half white, right half green; the top-left 2x2 is red.
      pattern = Bitmap.new(8, 8)
      pattern.fill_rect(0, 0, 4, 8, Color.new(255, 255, 255, 255))
      pattern.fill_rect(4, 0, 4, 8, Color.new(0, 255, 0, 255))
      pattern.fill_rect(0, 0, 2, 2, Color.new(255, 0, 0, 255))

      plain = Sprite.new
      plain.bitmap = pattern
      plain.x = 10
      plain.y = 20
      size = [plain.width, plain.height]
      show("sprite.plain", look([10, 20], [11, 21], [14, 24], [17, 27], [18, 28]) { [plain] })
      show("sprite.plain_size", size)

      selected = Sprite.new
      selected.bitmap = pattern
      selected.src_rect.set(4, 0, 4, 8)
      selected.x = 10
      selected.y = 20
      size = [selected.width, selected.height]
      show("sprite.src_rect", [size, look([10, 20], [13, 27], [14, 20]) { [selected] }])

      zoomed = Sprite.new
      zoomed.bitmap = pattern
      zoomed.x = 10
      zoomed.y = 20
      zoomed.ox = 4
      zoomed.oy = 4
      zoomed.zoom_x = 2.0
      zoomed.zoom_y = 2.0
      show("sprite.zoom", look([2, 12], [5, 15], [13, 23], [14, 24]) { [zoomed] })

      mirrored = Sprite.new
      mirrored.bitmap = pattern
      mirrored.x = 10
      mirrored.y = 20
      mirrored.mirror = true
      show("sprite.mirror", look([10, 20], [13, 20], [14, 20], [17, 20]) { [mirrored] })

      faded = Sprite.new
      faded.bitmap = pattern
      faded.x = 10
      faded.y = 20
      faded.opacity = 128
      show("sprite.opacity", look([10, 20], [14, 20]) { [faded] })

      added = Sprite.new
      added.bitmap = pattern
      added.x = 10
      added.y = 20
      added.blend_type = 1
      subtracted = Sprite.new
      subtracted.bitmap = pattern
      subtracted.x = 10
      subtracted.y = 30
      subtracted.blend_type = 2
      show("sprite.blend", look([10, 20], [10, 30]) { [added, subtracted] })

      tinted = Sprite.new
      tinted.bitmap = pattern
      tinted.x = 10
      tinted.y = 20
      tinted.color = Color.new(0, 0, 255, 255)
      toned = Sprite.new
      toned.bitmap = pattern
      toned.x = 10
      toned.y = 30
      toned.tone = Tone.new(0, -255, 0, 0)
      show("sprite.color_tone", look([10, 20], [14, 20], [10, 30], [14, 30]) { [tinted, toned] })

      flashing = Sprite.new
      flashing.bitmap = pattern
      flashing.x = 10
      flashing.y = 20
      flashing.flash(Color.new(255, 0, 0, 255), 10)
      show("sprite.flash", look([10, 20], [14, 20]) { [flashing] })

      waved = Sprite.new
      waved.bitmap = pattern
      waved.x = 10
      waved.y = 20
      waved.wave_amp = 8
      waved.wave_phase = 90.0
      show("sprite.wave", look([10, 20], [18, 20], [18, 24], [10, 24]) { [waved] })

      bushed = Sprite.new
      bushed.bitmap = pattern
      bushed.x = 10
      bushed.y = 20
      bushed.bush_depth = 4
      show("sprite.bush", look([10, 20], [10, 23], [10, 24], [10, 27]) { [bushed] })

      under = Sprite.new
      under.bitmap = pattern
      under.x = 10
      under.y = 20
      under.z = 0
      over = Sprite.new
      over.bitmap = pattern
      over.x = 12
      over.y = 22
      over.z = 5
      show("sprite.z_order", look([10, 20], [13, 25], [15, 26]) { [under, over] })

      # RGSS1: equal z is creation order, so the sprite made later is on top even
      # though its y is smaller. RGSS2 would order these two by y instead.
      first = Sprite.new
      first.bitmap = pattern
      first.x = 10
      first.y = 20
      second = Sprite.new
      second.bitmap = pattern
      second.x = 12
      second.y = 22
      show("sprite.stamp", look([10, 20], [13, 25], [15, 26]) { [first, second] })

      gone = Sprite.new
      gone.bitmap = pattern
      gone.x = 10
      gone.y = 20
      gone.dispose
      freed = Bitmap.new(8, 8)
      freed.fill_rect(0, 0, 8, 8, Color.new(0, 0, 255, 255))
      orphan = Sprite.new
      orphan.bitmap = freed
      orphan.x = 10
      orphan.y = 40
      freed.dispose
      show("sprite.disposed", look([10, 20], [10, 40]) { [gone, orphan] })

      viewport = Viewport.new(100, 50, 20, 10)
      inside = Sprite.new(viewport)
      inside.bitmap = pattern
      inside.x = 0
      inside.y = 0
      clipped = Sprite.new(viewport)
      clipped.bitmap = pattern
      clipped.x = 16
      clipped.y = 4
      show("sprite.viewport", look([100, 50], [103, 53], [119, 59], [116, 54], [120, 50]) { [inside, clipped, viewport] })

      # A plane covers its whole viewport: the 8x8 bitmap repeats over it.
      flat = Plane.new
      flat.bitmap = pattern
      show("plane.plain", look([0, 0], [4, 0], [8, 0], [12, 4], [639, 479]) { [flat] })

      moved = Plane.new
      moved.bitmap = pattern
      moved.ox = 4
      moved.oy = 4
      show("plane.offset_zoom", look([8, 4], [12, 4], [16, 4]) { [moved] })

      scaled = Plane.new
      scaled.bitmap = pattern
      scaled.zoom_x = 2.0
      scaled.zoom_y = 2.0
      show("plane.zoom", look([0, 0], [4, 0], [8, 0], [16, 0]) { [scaled] })

      effects = Plane.new
      effects.bitmap = pattern
      effects.opacity = 128
      effects.color = Color.new(0, 0, 255, 255)
      show("plane.effects", look([0, 0], [4, 0]) { [effects] })

      System.puts("RUNNER: end sprites")
    RUBY
  ]
}
