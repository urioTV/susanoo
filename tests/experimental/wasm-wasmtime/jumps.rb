# Non-local exits out of blocks: `break`, `throw` and a rescued exception that
# leave a `vm_exec` through its handler. On CRuby/WASI each VM tag owns a 24 KiB
# heap jump buffer; the handler used to pop the tag without freeing it, so a
# game that does this every frame (Essentials) grew the heap by hundreds of KiB
# a frame until the guest ran out of memory.
Graphics.frame_rate = 1000
frames = 600
frames.times do |index|
  20.times { [1].each { break } }
  20.times { catch(:out) { [1].each { throw :out } } }
  20.times { [1].each { begin; raise "x"; rescue; end } }
  Graphics.update
end
System.puts "WASM_JUMPS ok frames=#{frames}"
