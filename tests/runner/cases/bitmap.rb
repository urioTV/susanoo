# sentinel: RUNNER: end bitmap
# The Bitmap object: its pixels, its text and its Font, as a script sees them.
#
# This case is the port's own referee (docs/cpp-free.md, the Bitmap wave): the
# object, its typed data and its methods are Rust's now, its state and its
# algorithms are the host's, and the engine's C++ keeps a `Bitmap *` handle.
# Every fact below is an invariant the C++ produced, so a change here is a
# change in behaviour, not in implementation.
#
# Facts recorded here:
#   bitmap.size         a new bitmap is what was asked for, and rect agrees
#   bitmap.pixels       fill_rect takes the normalised colour, get_pixel reads
#                       the byte channels back; set_pixel and clear_rect follow
#   bitmap.raw          raw_data is width * height * 4 bytes, and raw_data= reads
#                       the same bytes back (the pixels survive a round trip)
#   bitmap.copy         dup and snap_to_bitmap copy the pixels: a change to the
#                       copy is not a change to the original
#   bitmap.font         a bitmap has a Font of its own (not the one assigned), and
#                         font= copies the values into it, keeping its identity
#   bitmap.text_size    the metrics of a string are a Rect with a positive height
#   bitmap.text         draw_text takes the packet the Font objects it holds
#                       make (the colours are theirs), and draws nothing it
#                       refuses
#   bitmap.snap         Bitmap#snap_to_bitmap(frame) copies one frame of an
#                       animated bitmap as a static bitmap (it refuses a static
#                       bitmap, as the C++ did), and Graphics.snap_to_bitmap is
#                       a live Bitmap of the screen's size
#   bitmap.animation    add_frame turns the bitmap into an animation; the frame
#                       count, the current frame and animated? follow, and
#                       operations a static bitmap needs refuse it no longer
#   bitmap.dispose      dispose frees the pixels; disposed? says so and every
#                       method raises the engine's RGSSError afterwards
#   bitmap.drawn        a Sprite draws its `Bitmap *` into the frame: the scene
#                       element's handle (hostTexture, width, height) and the
#                       screenshot of the same frame agree
#   bitmap.screenshot   Graphics.screenshot writes the screen through the same
#                       handle a Bitmap uses, and the file reads back at the
#                       screen's size
#   bitmap.max_size     the host's texture limit is a positive number
CASE = {
  "sections" => [
    [1, "Bitmap", <<~'RUBY']
      def show(label, value); System.puts("RUNNER: #{label} #{value.inspect}"); end
      def raised
        yield
        "none"
      rescue Exception => e
        "#{e.class}: #{e.message}"
      end

      b = Bitmap.new(8, 4)
      show("bitmap.size", [b.width, b.height, [b.rect.x, b.rect.y, b.rect.width, b.rect.height]])

      b.fill_rect(0, 0, 8, 4, Color.new(255, 128, 0, 255))
      show("bitmap.pixels", [b.get_pixel(0, 0), b.get_pixel(7, 3)])
      b.set_pixel(1, 1, Color.new(10, 20, 30, 40))
      show("bitmap.set_pixel", b.get_pixel(1, 1))
      b.clear_rect(0, 0, 2, 2)
      show("bitmap.clear_rect", [b.get_pixel(0, 0), b.get_pixel(1, 1), b.get_pixel(2, 2)])

      raw = b.raw_data
      show("bitmap.raw", [raw.bytesize, raw.bytesize == 8 * 4 * 4])
      c = Bitmap.new(8, 4)
      c.raw_data = raw
      show("bitmap.raw_round_trip", c.raw_data == raw)

      copy = b.dup
      copy.set_pixel(0, 0, Color.new(1, 2, 3, 4))
      show("bitmap.copy", [copy.get_pixel(0, 0) == b.get_pixel(0, 0), copy.width])

      own = b.font
      other = Font.new
      other.size = 42
      b.font = other
      show("bitmap.font", [own.class.to_s, b.font.equal?(other), b.font.size, own.size])

      show("bitmap.text_size", [b.text_size("Hello").height > 0, b.text_size("Hello").class.to_s])
      b.fill_rect(0, 0, 8, 4, Color.new(0, 0, 0, 255))
      other.color = Color.new(255, 255, 255, 255)
      show("bitmap.text", [raised { b.draw_text(0, 0, 8, 4, "Hi") },
                           raised { b.draw_text(Rect.new(0, 0, 8, 4), "Hi", 1) }])


      an = Bitmap.new(2, 2)
      show("bitmap.animation", [an.animated?, an.frame_count, an.current_frame])
      an.add_frame(Bitmap.new(2, 2), 0)
      an.add_frame(Bitmap.new(2, 2), -1)
      show("bitmap.animation_frames", [an.animated?, an.frame_count, an.current_frame])
      an.next_frame
      show("bitmap.animation_next", an.current_frame)

      snap = an.snap_to_bitmap(0)
      show("bitmap.snap", [snap.width, snap.height, snap.animated?,
                           raised { b.snap_to_bitmap(0) }])
      shot = Graphics.snap_to_bitmap
      show("bitmap.screen_snap", [shot.class.to_s, shot.disposed?, shot.width, shot.height])

      gone = Bitmap.new(4, 4)
      gone.dispose
      show("bitmap.dispose", [gone.disposed?, raised { gone.width }, raised { gone.get_pixel(0, 0) }])
      show("bitmap.dispose_twice", [raised { gone.dispose }, gone.disposed?])

      drawn = Bitmap.new(4, 4)
      drawn.fill_rect(0, 0, 4, 4, Color.new(0, 0, 255, 255))
      sprite = Sprite.new
      sprite.bitmap = drawn
      sprite.x = 2
      sprite.y = 3
      frame = Graphics.snap_to_bitmap
      show("bitmap.drawn", [frame.get_pixel(3, 4), frame.get_pixel(9, 9)])

      # Written under System.data_directory (the writable save root): the game
      # folder is read-only to a guest. A Bitmap loads names from the game only,
      # so the size is read back from the PNG header (IHDR: width, height).
      shot = File.join(System.data_directory, "screen.png")
      Dir.mkdir(System.data_directory) rescue nil
      Graphics.screenshot(shot)
      head = File.binread(shot, 24)
      show("bitmap.screenshot", head.byteslice(16, 8).unpack("NN"))
      show("bitmap.max_size", Bitmap.max_size > 0)
      System.puts("RUNNER: end bitmap")
    RUBY
  ]
}
