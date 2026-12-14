# Prepend this probe to the fixture's Main script to exercise the embedded VM.
# A Font stores a borrowed pointer to the Color owned by its original wrapper.
# Never keep that wrapper alive on the test stack across the collection.
def check_font_assignment(font, property)
  original = font.send(property)
  input = Color.new(12, 34, 56, 255)
  result = font.send("#{property}=", input)
  raise 'setter return value' unless result.equal?(input)
  raise "#{property} wrapper replaced" unless font.send(property).equal?(original)
  input.red = 99
  raise 'aliased input' unless original.red == 12 && original.alpha == 255
end

font = Font.new
properties = [:color]
properties << :out_color if font.respond_to?(:out_color)
properties.each { |property| check_font_assignment(font, property) }
32.times do |i|
  GC.start
  matches = Array.new(256) { /([a-z]+)([0-9]+)/.match('rgb255') }
  properties.each do |property|
    font.send("#{property}=", Color.new(i, 2, 3, 255))
    raise 'stale font color' unless font.send(property).red == i
  end
  raise 'damaged match data' unless matches.all? { |m| m[2] == '255' && m.begin(2) == 3 }
end
System.puts("PKFIX: OK font_color_gc #{properties.join(',')} 32 collections")
