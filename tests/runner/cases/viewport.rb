# sentinel: RUNNER: end viewport
# What a Viewport does to the picture: the rectangle its children are clipped
# to, the origin that moves them, the effects it lays over them, the z order its
# scene takes part in, and what its disposal does to the children it holds.
#
# This case is the referee of the wave that moves Viewport's object, its
# rectangle, its effects and its scene out of the C++ facade
# (docs/cpp-free.md, "Viewport with no C++ object"): every pixel below was
# produced by the engine before the move, and a change in it is a change in
# behaviour, not in implementation.
#
# The frame is read with Graphics.snap_to_bitmap, as `sprites.rb` and
# `windows.rb` do; the screen is opaque black where nothing was drawn.
#
# Facts recorded here:
#   viewport.clip        an element inside a viewport is clipped to its
#                        rectangle; the screen around it is untouched
#   viewport.origin      ox/oy move the children, the rectangle stays the clip
#   viewport.rect_set    a script changing the Rect object in place moves the
#                        geometry its children are laid out in
#   viewport.effects     the colour and the tone are laid over the children,
#                        inside the clip only
#   viewport.gray        a tone with a grey component replaces the pixels with a
#                        greyed snapshot of themselves, inside the clip only
#   viewport.flash_hides an empty flash hides the children for its duration, and
#                        they come back after it has run out
#   viewport.order       a viewport takes its place in the screen's z order, and
#                        an element outside it is never clipped by it
#   viewport.visible     a hidden viewport draws nothing, and shows again
#   viewport.reparent    viewport= moves a child to the new viewport's clip and
#                        leaves the old one; neither viewport is disposed
#   viewport.moved_cascade disposing the first viewport leaves the moved child
#                        alone; the second one disposes it
#   viewport.cascade     disposing a viewport disposes the Sprite, Plane and
#                        Window it holds, and none of them draws afterwards
#   viewport.child_after disposing a child whose viewport is gone is a no-op
CASE = {
  "sections" => [
    [1, "Viewport", <<~'RUBY']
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

      # 8x8: white, with the top-left 2x2 red.
      pattern = Bitmap.new(8, 8)
      pattern.fill_rect(0, 0, 8, 8, Color.new(255, 255, 255, 255))
      pattern.fill_rect(0, 0, 2, 2, Color.new(255, 0, 0, 255))

      # The clip: a 20x10 viewport at (100, 50) holding two 8x8 sprites, the
      # second sticking out of its right and bottom edges.
      clip_vp = Viewport.new(100, 50, 20, 10)
      inside = Sprite.new(clip_vp)
      inside.bitmap = pattern
      inside.x = 0
      inside.y = 0
      sticking = Sprite.new(clip_vp)
      sticking.bitmap = pattern
      sticking.x = 16
      sticking.y = 4
      show("viewport.clip",
           look([100, 50], [101, 51], [116, 54], [119, 59], [99, 49], [120, 50], [100, 60]) do
             [inside, sticking, clip_vp]
           end)

      # The origin: the same children, moved by ox/oy inside the same clip.
      origin_vp = Viewport.new(100, 50, 20, 10)
      origin_vp.ox = 5
      origin_vp.oy = 3
      moved_inside = Sprite.new(origin_vp)
      moved_inside.bitmap = pattern
      moved_inside.x = 0
      moved_inside.y = 0
      show("viewport.origin", look([95, 47], [100, 50], [102, 52], [103, 53], [100, 47]) { [moved_inside, origin_vp] })

      # A script changing the Rect object in place (`Rect#set`) moves the
      # geometry: the rectangle is both the clip and the layout.
      rect_vp = Viewport.new(100, 50, 20, 10)
      rect = rect_vp.rect
      rect_sprite = Sprite.new(rect_vp)
      rect_sprite.bitmap = pattern
      rect_sprite.x = 0
      rect_sprite.y = 0
      before = sample([100, 50], [150, 80])
      rect.set(150, 80, 10, 10)
      after = sample([100, 50], [150, 80])
      rect.x = 170
      moved = sample([150, 80], [170, 80])
      show("viewport.rect_set", [before, after, moved])
      rect_sprite.dispose
      rect_vp.dispose

      # The effects: a colour and a tone over a white sprite, inside the clip.
      effect_vp = Viewport.new(100, 50, 20, 10)
      effect_sprite = Sprite.new(effect_vp)
      effect_sprite.bitmap = pattern
      effect_sprite.x = 0
      effect_sprite.y = 0
      effect_vp.color = Color.new(0, 0, 255, 255)
      colored = sample([100, 50], [119, 59], [99, 49], [120, 50])
      effect_vp.color = Color.new(0, 0, 0, 0)
      effect_vp.tone = Tone.new(40, 0, 0, 0)
      toned = sample([100, 50], [119, 59], [99, 49])
      show("viewport.effects", [colored, toned])
      effect_vp.tone = Tone.new(0, 0, 0, 0)
      effect_sprite.dispose
      effect_vp.dispose

      # A grey tone replaces the pixels with a greyed snapshot of themselves.
      gray_vp = Viewport.new(100, 50, 20, 10)
      gray_sprite = Sprite.new(gray_vp)
      gray_sprite.bitmap = pattern
      gray_sprite.x = 0
      gray_sprite.y = 0
      gray_vp.tone = Tone.new(0, 0, 0, 255)
      shown = sample([100, 50], [119, 59], [99, 49])
      show("viewport.gray", shown)
      gray_vp.tone = Tone.new(0, 0, 0, 0)
      gray_sprite.dispose
      gray_vp.dispose

      # An empty flash hides what the viewport holds, not just its effects.
      flash_vp = Viewport.new(100, 50, 20, 10)
      flash_sprite = Sprite.new(flash_vp)
      flash_sprite.bitmap = pattern
      flash_sprite.x = 0
      flash_sprite.y = 0
      lit = sample([100, 50])
      flash_vp.flash(nil, 3)
      hidden = sample([100, 50])
      4.times { flash_vp.update }
      back = sample([100, 50])
      show("viewport.flash_hides", [lit, hidden, back])
      flash_sprite.dispose
      flash_vp.dispose

      # The order: a viewport takes its z among the screen's elements, and its
      # clip is its own (an element outside it is not clipped).
      order_vp = Viewport.new(100, 50, 20, 10)
      order_sprite = Sprite.new(order_vp)
      order_sprite.bitmap = pattern
      order_sprite.x = 0
      order_sprite.y = 0
      over = Sprite.new
      over.bitmap = Bitmap.new(8, 8)
      over.bitmap.fill_rect(0, 0, 8, 8, Color.new(0, 0, 255, 255))
      over.x = 100
      over.y = 50
      over.z = 200
      under_first = sample([100, 50], [102, 52])
      order_vp.z = 300
      over_first = sample([100, 50], [102, 52])
      show("viewport.order", [under_first, over_first])
      over.dispose
      order_sprite.dispose
      order_vp.dispose

      # Hidden: the viewport is not in the screen's plan at all.
      hidden_vp = Viewport.new(100, 50, 20, 10)
      hidden_sprite = Sprite.new(hidden_vp)
      hidden_sprite.bitmap = pattern
      hidden_sprite.x = 0
      hidden_sprite.y = 0
      shown = sample([100, 50])
      hidden_vp.visible = false
      gone = sample([100, 50])
      hidden_vp.visible = true
      again = sample([100, 50])
      show("viewport.visible", [shown, gone, again])
      hidden_sprite.dispose
      hidden_vp.dispose

      # Reparenting: viewport= moves the child to the new viewport's scene and
      # clip; the old one is left empty and neither viewport is disposed.
      first_vp = Viewport.new(100, 50, 20, 10)
      second_vp = Viewport.new(300, 50, 20, 10)
      moving = Sprite.new(first_vp)
      moving.bitmap = pattern
      moving.x = 0
      moving.y = 0
      initial = sample([100, 50], [300, 50])
      moving.viewport = second_vp
      reparented = sample([100, 50], [300, 50])
      flags = [first_vp.disposed?, second_vp.disposed?, moving.disposed?]
      first_vp.dispose
      after_first = sample([300, 50])
      moved_flags = [first_vp.disposed?, second_vp.disposed?, moving.disposed?]
      second_vp.dispose
      cascaded = [moving.disposed?, second_vp.disposed?]
      show("viewport.reparent", [initial, reparented, flags])
      show("viewport.moved_cascade", [after_first, moved_flags, cascaded])

      # The cascade: disposing the viewport disposes the Sprite, Plane and
      # Window it holds, and nothing of it draws afterwards.
      cascade_vp = Viewport.new(100, 50, 40, 30)
      cascade_sprite = Sprite.new(cascade_vp)
      cascade_sprite.bitmap = pattern
      cascade_sprite.x = 0
      cascade_sprite.y = 0
      cascade_plane = Plane.new(cascade_vp)
      cascade_plane.bitmap = pattern
      skin = Bitmap.new(128, 128)
      skin.fill_rect(0, 0, 128, 128, Color.new(64, 64, 64, 255))
      cascade_window = Window.new(cascade_vp)
      cascade_window.windowskin = skin
      alive = [cascade_vp.disposed?, cascade_sprite.disposed?,
               cascade_plane.disposed?, cascade_window.disposed?]
      cascade_vp.dispose
      dead = [cascade_vp.disposed?, cascade_sprite.disposed?,
              cascade_plane.disposed?, cascade_window.disposed?]
      pixels = sample([100, 50], [110, 60])
      show("viewport.cascade", [alive, dead, pixels])

      # A child disposed after its viewport is a no-op, not an error.
      late_vp = Viewport.new(100, 50, 20, 10)
      late_sprite = Sprite.new(late_vp)
      late_vp.dispose
      late_sprite.dispose
      show("viewport.child_after", [late_vp.disposed?, late_sprite.disposed?])

      System.puts("RUNNER: end viewport")
    RUBY
  ]
}
