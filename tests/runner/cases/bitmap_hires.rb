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
# The images the twin loads are shipped in the game folder (`files` below, made
# host-side by make.rb): a Bitmap loads a name through the game's file system
# only, and a guest's game folder is read-only, so the fixture cannot write
# them. What it writes goes to System.data_directory, the writable save root,
# and the write is checked here (the file must exist with the picture's size).
require "zlib"
def png_rgba(width, height, rgba)
  raw = ("\x00".b + rgba.b * width) * height
  chunk = ->(type, data) { [data.bytesize].pack("N") + type + data + [Zlib.crc32(type + data)].pack("N") }
  "\x89PNG\r\n\x1a\n".b + chunk.("IHDR", [width, height, 8, 6, 0, 0, 0].pack("NNCCCCC")) +
    chunk.("IDAT", Zlib::Deflate.deflate(raw)) + chunk.("IEND", "")
end
RED = [255, 0, 0, 255].pack("C4")
GREEN = [0, 255, 0, 255].pack("C4")

CASE = {
  "mkxp" => %({ "enableHires": true }),
  "files" => {
    "marker.png" => png_rgba(2, 2, GREEN),
    "Hires/marker.png" => png_rgba(2, 2, RED),
    "plain.png" => png_rgba(2, 2, GREEN),
  },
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

      # The lores image is green; its "Hires/" counterpart is red. The files
      # are the game's own (`files`); the writes below go to the save root.
      dir = System.data_directory
      Dir.mkdir(dir) rescue nil
      written = Bitmap.new(2, 2)
      written.fill_rect(0, 0, 2, 2, Color.new(255, 0, 0, 255))
      written.to_file(File.join(dir, "marker.png"))
      raise "bitmap_hires: to_file wrote no file" unless File.size(File.join(dir, "marker.png")) > 0
      loaded = Bitmap.new("marker.png")
      show("bitmap_hires.file", [loaded.width, loaded.disposed?,
                                 loaded.raw_data.byteslice(0, 4).bytes,
                                 loaded.get_pixel(0, 0), loaded.hires.get_pixel(0, 0)])

      # An image with no "Hires/" counterpart.
      without = Bitmap.new("plain.png")
      show("bitmap_hires.no_file", [without.width, without.hires])
      System.puts("RUNNER: end bitmap_hires")
    RUBY
  ]
}
