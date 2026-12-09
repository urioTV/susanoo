# The rewind half of the same machinery: after the raise above, the VM has to
# be usable again, with a fresh table. A stubbed (no-op) setjmp would leave the
# Asyncify state unwound and this eval would not run.
begin
  t = Table.new(1, 1, 1)
  t[0, 0, 0] = 5
  rect, color, tone, table = Marshal.load(Marshal.dump([
    Rect.new(2, 4, 8, 16), Color.new(20, 40, 60, 80), Tone.new(-12, 31, 2, 3), t
  ]))
  raise 'Table data lost' unless table[0] == 5
  raise 'Rect data lost' unless [rect.x, rect.y, rect.width, rect.height] == [2, 4, 8, 16]
  raise 'Color data lost' unless [color.red, color.green, color.blue, color.alpha] == [20, 40, 60, 80]
  channels = [tone.red, tone.green, tone.blue, tone.gray]
  raise "Tone data lost: #{channels.inspect}" unless channels == [-12, 31, 2, 3]
  viewport = Viewport.new(rect)
  sprite = Sprite.new(viewport)
  sprite.x, sprite.y, sprite.z = -12, 31, 2
  sprite.tone = tone
  raise 'Sprite values lost' unless [sprite.x, sprite.y, sprite.z, sprite.tone.red] == [-12, 31, 2, -12]
  raise 'Sprite lost its parent' unless sprite.viewport.equal?(viewport)
  sprite.dispose
  raise 'Sprite disposal lost' unless sprite.disposed?
  viewport.dispose
  "alive|#{table.xsize},#{table.ysize},#{table.zsize}|#{table[0, 0, 0]}|sprite"
rescue StandardError => error
  "failed: #{error.class}: #{error.message}"
end
