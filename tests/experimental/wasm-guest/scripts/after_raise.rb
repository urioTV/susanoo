# The rewind half of the same machinery: after the raise above, the VM has to
# be usable again, with a fresh table. A stubbed (no-op) setjmp would leave the
# Asyncify state unwound and this eval would not run.
t = Table.new(1, 1, 1)
t[0, 0, 0] = 5
"alive|#{t.xsize},#{t.ysize},#{t.zsize}|#{t[0, 0, 0]}"
