# Enough frames to cover the former machine-stack exhaustion at about 3800.
Graphics.frame_rate = 1000
frames = 4200
frames.times do |index|
  # A rescue in the game's own fiber: each used to cost machine stack.
  begin
    raise "frame #{index}" if (index % 3).zero?
  rescue RuntimeError
    nil
  end
  begin
    nil.no_such_method
  rescue NoMethodError
    nil
  end
  Graphics.update
  expected = index + 1
  raise "update hook: #{$wasm_longrun_ticks.inspect}, expected #{expected}" unless $wasm_longrun_ticks == expected
end
System.puts "WASM_LONG_RUN ok frames=#{frames} ticks=#{$wasm_longrun_ticks}"
