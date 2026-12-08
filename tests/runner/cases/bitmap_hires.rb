# sentinel: RUNNER: end bitmap_hires
# A bitmap's hires twin, with enableHires on: the "doubled picture" case the
# Bitmap port must keep (docs/cpp-free.md, the Bitmap wave).
#
# Facts recorded here:
#   bitmap_hires.twin       Bitmap.new makes the companion the configuration
#                           asks for, the Ruby object holds it as #hires, and it
#                           is a bitmap of its own
#   bitmap_hires.cleared    #hires= nil detaches it, and #hires reads nil
#   bitmap_hires.dispose    disposing the lores bitmap disposes its twin: the
#                           Ruby object that still holds it says disposed?, and
#                           its methods raise the engine's RGSSError
#   bitmap_hires.file       a "Hires/<name>" file next to the loaded image is
#                           loaded as the twin: the lores' own bytes are the
#                           plain image and the twin's are the replacement's
#                           (get_pixel on a lores bitmap reads through its twin,
#                           as the host's pixel path always did; raw_data does
#                           not)
#   bitmap_hires.no_file    an image with no "Hires/" counterpart has no twin
CASE = {
  "mkxp" => %({ "enableHires": true }),
  "sections" => [
    [1, "BitmapHires", <<~'RUBY']
      def show(label, value); System.puts("RUNNER: #{label} #{value.inspect}"); end
      def raised
        yield
        "none"
      rescue Exception => e
        "#{e.class}: #{e.message}"
      end

      b = Bitmap.new(8, 4)
      twin = b.hires
      show("bitmap_hires.twin", [twin.class.to_s, twin.width, twin.height, twin.disposed?, b.mega?])

      b.hires = nil
      show("bitmap_hires.cleared", [b.hires, twin.disposed?])

      gone = Bitmap.new(4, 4)
      gone.hires
      gone.dispose
      show("bitmap_hires.dispose", [gone.disposed?, gone.hires.disposed?, raised { gone.hires.width }])

      # The lores image is red; its "Hires/" counterpart is green.
      Dir.mkdir("Hires") rescue nil
      red = Bitmap.new(2, 2)
      red.fill_rect(0, 0, 2, 2, Color.new(255, 0, 0, 255))
      red.to_file("Hires/marker.png")
      green = Bitmap.new(2, 2)
      green.fill_rect(0, 0, 2, 2, Color.new(0, 255, 0, 255))
      green.to_file("marker.png")
      loaded = Bitmap.new("marker.png")
      show("bitmap_hires.file", [loaded.width, loaded.disposed?,
                                 loaded.raw_data.byteslice(0, 4).bytes,
                                 loaded.get_pixel(0, 0), loaded.hires.get_pixel(0, 0)])

      # A second file with no "Hires/" counterpart.
      plain = Bitmap.new(2, 2)
      plain.to_file("plain.png")
      without = Bitmap.new("plain.png")
      show("bitmap_hires.no_file", [without.width, without.hires])
      System.puts("RUNNER: end bitmap_hires")
    RUBY
  ]
}
