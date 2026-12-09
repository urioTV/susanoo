# The guest probe's main script: every line goes through the real `Table`
# of `crates/susanoo-ruby` (`table.rs`), whose object is the real
# `susanoo_scene::Table` boxed by the guest's `ValueObjects`.
#
# The result is compared byte for byte by the host, so the expectations are in
# `host/src/main.rs` (EXPECTED_TABLE); keep the two in step.
t = Table.new(3, 2)
t[1, 1] = 7
t[0, 0] = -3
resized = t.resize(2, 3)

[
  RUBY_VERSION,
  RUBY_PLATFORM,
  # Defined by the linked Rust class: no Ruby source behind it.
  Table.instance_method(:[]).source_location.nil?,
  [t.xsize, t.ysize, t.zsize].join(","),
  t[1, 1],
  # Outside the table: `nil`, as the C++ answered.
  t[2, 2].inspect,
  t[-1, 0].inspect,
  resized.inspect,
  (t[1, 1] = 9).inspect,
  t[1, 1],
  # A negative size is 0 (`max(0, NUM2INT(v))`).
  Table.new(-3, 2).xsize,
].join("|")
