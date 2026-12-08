# sentinel: RUNNER: end windows
# What an RGSS1 `Window` puts on the screen: its base, its frame, its controls
# and its contents, as pixels a script can read back.
#
# This case is the referee of the wave that moves a Window's own state and
# frame into Rust (docs/cpp-free.md, "What is left", step 2): the windowskin,
# the contents and the cursor rectangle it points at, the gathering of its
# frame and its quads, and the offscreen target of a translucent base are the
# host's. The dump below was taken with the C++ facade still gathering the
# frame, so a change in it is a change in behaviour, not in implementation.
#
# The frame is read with Graphics.snap_to_bitmap, which draws the screen's own
# scene and hands the pixels back (`sprites.rb` does the same). The screen is
# opaque black where nothing was drawn.
#
# Facts recorded here:
#   window.base        the nine-piece base: the skin's background slot over the
#                      middle, the four borders and the four corners at the
#                      window's edges, and black outside
#   window.tiled       `stretch = false` tiles the background slot instead of
#                      stretching it: (0,0) and (64,0) of the skin land 64 px
#                      apart, where stretching puts the second one elsewhere
#   window.cursor      `cursor_rect` draws the skin's cursor slot as nine
#                      pieces inside the window, and nothing where it is not
#   window.cursor_blink  an active window's cursor fades over updates
#   window.cursor_identity  `cursor_rect` is one object for the life of the
#                      window, and changing it in place moves the cursor
#   window.contents    the contents bitmap is drawn at (16, 16) of the window,
#                      clipped to the padded rectangle, and follows ox/oy
#   window.contents_opacity  contents_opacity 0 draws no contents
#   window.arrows      a scrolling window with a bigger contents draws the four
#                      scroll arrows from the skin's arrow slots
#   window.pause       `pause` draws the skin's pause slot, faded in over
#                      updates
#   window.layers      the base sits at z and the controls at z + 2: a sprite
#                      at z + 1 covers the base and is covered by the cursor
#   window.opacity     opacity < 255 draws the base through an offscreen target
#   window.back_opacity  back_opacity scales the background only, not the frame
#   window.skin_live   the pixels are read from the windowskin every frame
#   window.skin_disposed  a disposed windowskin draws no base and no controls,
#                      but the contents are still drawn
#   window.visible     a hidden window and a disposed one draw neither part
#   window.viewport    a window inside a viewport is offset and clipped by it
CASE = {
  "sections" => [
    [1, "Windows", <<~'RUBY']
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
        Array(objects).each { |o| o.dispose rescue nil }
        found
      end

      # A 192x128 windowskin with one colour per slot the engine reads, so a
      # sampled pixel says which slot landed where.
      def skin
        b = Bitmap.new(192, 128)
        # The background slot (0,0,128,128): green, with a red (32,32) marker
        # and a yellow (96,32) one to tell stretching from tiling. They sit well
        # inside the slot, where the frame does not cover the background.
        b.fill_rect(0, 0, 128, 128, Color.new(0, 160, 0, 255))
        b.fill_rect(32, 32, 2, 2, Color.new(255, 0, 0, 255))
        b.fill_rect(96, 32, 2, 2, Color.new(255, 255, 0, 255))
        # The frame: four borders and four corners, each its own colour.
        b.fill_rect(144, 0, 32, 16, Color.new(0, 0, 255, 255))    # top
        b.fill_rect(144, 48, 32, 16, Color.new(128, 128, 0, 255)) # bottom
        b.fill_rect(128, 16, 16, 32, Color.new(255, 128, 0, 255)) # left
        b.fill_rect(176, 16, 16, 32, Color.new(0, 128, 255, 255)) # right
        b.fill_rect(128, 0, 16, 16, Color.new(0, 255, 255, 255))  # tl
        b.fill_rect(176, 0, 16, 16, Color.new(255, 0, 255, 255))  # tr
        b.fill_rect(128, 48, 16, 16, Color.new(0, 0, 128, 255))   # bl
        b.fill_rect(176, 48, 16, 16, Color.new(128, 0, 0, 255))   # br
        # The cursor slot (128,64,32,32) and the four pause frames.
        b.fill_rect(128, 64, 32, 32, Color.new(255, 0, 0, 255))
        b.fill_rect(160, 64, 16, 16, Color.new(255, 255, 255, 255))
        b.fill_rect(176, 64, 16, 16, Color.new(64, 64, 64, 255))
        b.fill_rect(160, 80, 16, 16, Color.new(96, 96, 96, 255))
        b.fill_rect(176, 80, 16, 16, Color.new(128, 128, 128, 255))
        # The four scroll arrows, inside the frame area and apart from it.
        b.fill_rect(144, 24, 8, 16, Color.new(255, 0, 255, 255))  # left
        b.fill_rect(168, 24, 8, 16, Color.new(0, 255, 255, 255))  # right
        b.fill_rect(152, 16, 16, 8, Color.new(255, 255, 0, 255))  # up
        b.fill_rect(152, 40, 16, 8, Color.new(0, 0, 255, 255))    # down
        b
      end

      # A contents bitmap: blue, with a white (0,0) marker, a green (8,8) one
      # and a yellow (8,0) one, so a scroll by 8 is visible.
      def content(w = 200, h = 200)
        b = Bitmap.new(w, h)
        b.fill_rect(0, 0, w, h, Color.new(0, 0, 255, 255))
        b.fill_rect(0, 0, 2, 2, Color.new(255, 255, 255, 255))
        b.fill_rect(8, 0, 2, 2, Color.new(255, 255, 0, 255))
        b.fill_rect(8, 8, 2, 2, Color.new(0, 255, 0, 255))
        b
      end

      # A window at (10, 20) of the given size with the skin above.
      def window(width, height)
        w = Window.new
        w.windowskin = skin
        w.x = 10
        w.y = 20
        w.width = width
        w.height = height
        w
      end

      # The base: stretched background slot in the middle, top border at the
      # top, left border on the left, the four corners at the edges, black
      # outside. Points are screen coordinates: the window is at (10, 20).
      plain = window(160, 96)
      show("window.base", look([10, 20], [90, 68], [80, 20], [10, 60],
                               [10 + 34, 20 + 34], [10 + 98, 20 + 34],
                               [10 + 159, 20 + 95], [9, 19], [170, 116]) { [plain] })

      # Tiled: the background slot's (32,32) marker is red and its (96,32) one
      # yellow, both at the same y and 64 px apart; a stretch puts the second
      # one somewhere else entirely (window.base records the stretched pixel).
      tiled = window(160, 96)
      tiled.stretch = false
      show("window.tiled", look([10 + 34, 20 + 34], [10 + 98, 20 + 34],
                                [10 + 34, 20 + 98], [10 + 130, 20 + 34]) { [tiled] })

      # The cursor: nine pieces of the skin's cursor slot, inside the window.
      cursor = window(160, 96)
      cursor.cursor_rect.set(0, 0, 64, 24)
      show("window.cursor", look([10 + 40, 20 + 30], [10 + 17, 20 + 17],
                                 [10 + 40, 20 + 14], [10 + 40, 20 + 41]) { [cursor] })

      # An active window blinks: the cursor walks its alpha ramp with every
      # update, so the same pixel fades.
      blink = window(160, 96)
      blink.cursor_rect.set(0, 0, 64, 24)
      blink_pixels = (0..2).map do |step|
        16.times { blink.update } if step == 1
        8.times { blink.update } if step == 2
        sample([10 + 40, 20 + 30]).first
      end
      blink.dispose
      show("window.cursor_blink", blink_pixels)

      # `cursor_rect` keeps its identity across reads and draws, and the object
      # the script holds is the one the frame reads.
      identity = window(160, 96)
      before = identity.cursor_rect.object_id
      same = identity.cursor_rect.equal?(identity.cursor_rect)
      sample([0, 0])
      after = identity.cursor_rect.object_id
      identity.cursor_rect.set(0, 0, 64, 24)
      moved = sample([10 + 40, 20 + 30])
      identity.dispose
      show("window.cursor_identity", [before == after, same, moved])

      # Contents: drawn at (16, 16) of the window, clipped to the padded
      # rectangle, scrolled by ox/oy.
      drawn = window(160, 96)
      drawn.contents = content
      show("window.contents", look([10 + 16, 20 + 16], [10 + 24, 20 + 24],
                                   [10 + 40, 20 + 40], [10 + 14, 20 + 50],
                                   [10 + 143, 20 + 16]) { [drawn] })

      scrolled = window(160, 96)
      scrolled.contents = content
      scrolled.ox = 8
      scrolled.oy = 8
      show("window.contents_scroll", look([10 + 16, 20 + 16], [10 + 16, 20 + 24],
                                          [10 + 40, 20 + 40]) { [scrolled] })

      hidden_contents = window(160, 96)
      hidden_contents.contents = content
      hidden_contents.contents_opacity = 0
      show("window.contents_opacity", look([10 + 40, 20 + 40]) { [hidden_contents] })

      # Every arrow: the contents is bigger than the padded rectangle in both
      # directions and ox/oy are past 0.
      arrows = window(160, 96)
      arrows.contents = content
      arrows.ox = 1
      arrows.oy = 1
      show("window.arrows", look([10 + 6, 20 + 45], [10 + 150, 20 + 45],
                                 [10 + 78, 20 + 6], [10 + 78, 20 + 86]) { [arrows] })

      # The pause sign fades in over updates (the first step is invisible).
      pausing = window(160, 96)
      pausing.pause = true
      pause_pixels = (0..2).map do |step|
        4.times { pausing.update } if step == 1
        5.times { pausing.update } if step == 2
        sample([10 + 78, 20 + 86]).first
      end
      pausing.dispose
      show("window.pause", pause_pixels)

      # Layers: the base is at z, a sprite at z + 1 covers it, and the controls
      # (the cursor) at z + 2 cover the sprite.
      cover = Bitmap.new(160, 96)
      cover.fill_rect(0, 0, 160, 96, Color.new(255, 255, 255, 255))
      layered = window(160, 96)
      layered.cursor_rect.set(0, 0, 64, 24)
      over = Sprite.new
      over.bitmap = cover
      over.x = 10
      over.y = 20
      over.z = 1
      show("window.layers", look([10 + 40, 20 + 50], [10 + 40, 20 + 30]) { [layered, over] })

      # A window above the sprite keeps both of its elements above it.
      above = window(160, 96)
      above.cursor_rect.set(0, 0, 64, 24)
      above.z = 5
      show("window.layers_above", look([10 + 40, 20 + 50], [10 + 40, 20 + 30]) { [above, over] })

      # A translucent base goes through an offscreen target: the skin's
      # background is mixed with the black behind it.
      translucent = window(160, 96)
      translucent.opacity = 128
      show("window.opacity", look([90, 68], [12, 22]) { [translucent] })

      # back_opacity scales the background only; the frame stays opaque.
      faded = window(160, 96)
      faded.back_opacity = 128
      show("window.back_opacity", look([90, 68], [80, 20]) { [faded] })

      # The pixels come from the windowskin every frame: painting into the
      # skin after the window was made changes the picture.
      live = window(160, 96)
      live_skin = live.windowskin
      shown = sample([90, 68]).first
      live_skin.fill_rect(0, 0, 128, 128, Color.new(0, 0, 255, 255))
      painted = sample([90, 68]).first
      live.dispose
      show("window.skin_live", [shown, painted])

      # A disposed windowskin draws no base and no controls; the contents do
      # not need it.
      orphan_skin = skin
      orphan = Window.new
      orphan.windowskin = orphan_skin
      orphan.contents = content
      orphan.x = 10
      orphan.y = 20
      orphan.width = 160
      orphan.height = 96
      orphan_skin.dispose
      show("window.skin_disposed", look([90, 68], [10 + 40, 20 + 40]) { [orphan] })

      # A hidden window and a disposed one draw neither part.
      hidden = window(160, 96)
      hidden.cursor_rect.set(0, 0, 64, 24)
      hidden.visible = false
      gone = window(160, 96)
      gone.cursor_rect.set(0, 0, 64, 24)
      gone.dispose
      show("window.visible", look([90, 68], [10 + 40, 20 + 30]) { [hidden, gone] })

      # Inside a viewport: offset by its origin, clipped to its rectangle.
      viewport = Viewport.new(100, 50, 40, 30)
      inside = Window.new(viewport)
      inside.windowskin = skin
      inside.x = 0
      inside.y = 0
      inside.width = 160
      inside.height = 96
      show("window.viewport", look([100 + 8, 50 + 8], [100 + 30, 50 + 20],
                                   [99, 49], [141, 81]) { [inside, viewport] })

      System.puts("RUNNER: end windows")
    RUBY
  ]
}
