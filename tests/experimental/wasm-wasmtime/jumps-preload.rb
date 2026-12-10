# The guest heap is linear memory: `ObjectSpace` cannot see malloc'd jump
# buffers, but the memory size can. GC.stat's malloc counters do not count
# ruby_xmalloc'd blocks freed by ruby_xfree, so they are not used here.
$wasm_jumps_frames = 0
module Graphics
  __susanoo_after_update do
    $wasm_jumps_frames += 1
    pages = Susanoo::Guest.__memory_size
    $wasm_jumps_start = pages if $wasm_jumps_frames == 50
    if $wasm_jumps_frames == 600
      grown = pages - $wasm_jumps_start
      raise "linear memory grew by #{grown} bytes" if grown > 16 * 1024 * 1024
      System.puts "WASM_JUMPS memory ok grown=#{grown}"
    end
  end
end
