# RGSS1 entry point for the Ruby surface dump.
#
# Prints, for every engine class, exactly what a script can observe: the
# ancestors, the constants, every instance and singleton method with its real
# arity, and the result of calling each of them the wrong way. The bindings are
# being moved from C++ to Rust class by class; this dump is the referee, so it
# must stay identical across that move. `tests/rbsurface/dump.sh` collects it.
#
# Everything here is deterministic and sorted: no object ids, no addresses, no
# timing. Anything that cannot be dumped faithfully is left out on purpose
# rather than with a placeholder, so a diff is always meaningful.

CLASSES = %w[
  Color Tone Rect Table Font Bitmap Graphics Sprite Plane Viewport Window
  Tilemap Input Audio RPG::Cache
].freeze

def describe(value)
  case value
  when nil then "nil"
  when true, false then value.to_s
  when Integer then "Integer #{value}"
  when Float then "Float #{format('%.6f', value)}"
  when String then "String #{value.inspect}"
  when Array then "Array #{value.map { |v| describe(v) }.join(',')}"
  else "#{value.class}"
  end
end

def attempt
  describe(yield)
rescue Exception => e
  "#{e.class}: #{e.message}"
end

def arity_of(unbound)
  arity = unbound.arity
  arity.negative? ? "var(#{unbound.parameters.size})" : arity.to_s
end

def dump_class(klass)
  kind = klass.is_a?(Module) && !klass.is_a?(Class) ? "module" : "class"
  parent = klass.is_a?(Class) ? klass.superclass : "-"
  System.puts("SURFACE: #{kind} #{klass.name} < #{parent}")
  klass.ancestors.each do |mod|
    next if mod == klass
    System.puts("SURFACE: ancestor #{klass.name} #{mod}")
  end
  klass.constants(false).map(&:to_s).sort.each do |name|
    begin
      System.puts("SURFACE: const #{klass.name} #{name} #{describe(klass.const_get(name))}")
    rescue Exception => e
      System.puts("SURFACE: const #{klass.name} #{name} #{e.class}")
    end
  end
  klass.instance_methods(false).map(&:to_s).sort.each do |name|
    unbound = klass.instance_method(name)
    System.puts("SURFACE: imethod #{klass.name} #{name} #{arity_of(unbound)}")
  end
  klass.singleton_methods(false).map(&:to_s).sort.each do |name|
    own = klass.singleton_class.instance_method(name)
    System.puts("SURFACE: smethod #{klass.name} #{name} #{arity_of(own)}")
  end
end

def dump_colours
  # The four-value classes: order of argument errors, defaults, coercion, the
  # Marshal form and what a fresh object reads back as.
  [["Color", ->(*a) { Color.new(*a) }],
   ["Tone", ->(*a) { Tone.new(*a) }],
   ["Rect", ->(*a) { Rect.new(*a) }]].each do |name, make|
    System.puts("SURFACE: probe #{name}.new() #{attempt { make.call }}")
    System.puts("SURFACE: probe #{name}.new(1) #{attempt { make.call(1) }}")
    System.puts("SURFACE: probe #{name}.new(1,2,3,4) #{attempt { make.call(1, 2, 3, 4) }}")
    System.puts("SURFACE: probe #{name}.new(1,2,3,4,5) #{attempt { make.call(1, 2, 3, 4, 5) }}")
    System.puts("SURFACE: probe #{name}.new(nil) #{attempt { make.call(nil) }}")
    System.puts("SURFACE: probe #{name}.new(1.9,2.9,3.9,4.9) " \
                "#{attempt { o = make.call(1.9, 2.9, 3.9, 4.9); [o] + %i[red green blue gray alpha x y width height].map { |m| o.respond_to?(m) ? o.send(m) : :none } }}")
    System.puts("SURFACE: probe #{name} dump #{attempt { Marshal.dump(make.call(1, 2, 3, 4)).unpack1('H*') }}")
  end
end

def dump_table
  table = Table.new(2, 3)
  System.puts("SURFACE: probe Table.new(2,3) #{[table.xsize, table.ysize, table.zsize, table[0, 0]].inspect}")
  System.puts("SURFACE: probe Table.new(2,3,4) #{attempt { t = Table.new(2, 3, 4); [t.xsize, t.ysize, t.zsize] }}")
  System.puts("SURFACE: probe Table.new() #{attempt { Table.new }}")
  System.puts("SURFACE: probe Table#[] -1 #{attempt { table[-1, 0] }}")
  System.puts("SURFACE: probe Table#[] out #{attempt { table[9, 9] }}")
  System.puts("SURFACE: probe Table#[]= nil #{attempt { table[0, 0] = nil }}")
  System.puts("SURFACE: probe Table#resize(1) #{attempt { t = Table.new(2, 3); t.resize(1); [t.xsize, t.ysize, t.zsize] }}")
  System.puts("SURFACE: probe Table dump #{attempt { t = Table.new(2, 3); t[0, 0] = -2; t[1, 2] = 32767; Marshal.dump(t).unpack1('H*') }}")
  System.puts("SURFACE: probe Table load #{attempt { Marshal.load(Marshal.dump(Table.new(3, 1))) .xsize }}")
end

def dump_dispose
  %w[Bitmap Font Sprite Plane Viewport Window Tilemap].each do |name|
    klass = Object.const_get(name)
    System.puts("SURFACE: probe #{name} new #{attempt { klass.new }}")
    object = begin
      klass.new
    rescue Exception
      nil
    end
    next unless object
    System.puts("SURFACE: probe #{name} dispose #{attempt { object.dispose }}")
    System.puts("SURFACE: probe #{name} disposed? #{attempt { object.disposed? }}")
    System.puts("SURFACE: probe #{name} dispose twice #{attempt { object.dispose }}")
    System.puts("SURFACE: probe #{name} after dispose #{attempt { object.disposed? }}")
  end
end

# What disposing one object takes down with it: in RGSS1 a viewport's
# elements, including one moved into it and not one moved out. (Bitmaps need
# a GPU this headless run does not have; main.rb's dispose_cascade step covers
# what disposing an attached bitmap does.)
def dump_dispose_cascade
  v = Viewport.new(0, 0, 32, 32)
  kids = [Sprite.new(v), Plane.new(v), Window.new(v)]
  moved = Sprite.new
  moved.viewport = v
  left = Sprite.new(v)
  left.viewport = nil
  v.dispose
  System.puts("SURFACE: probe Viewport dispose children #{(kids + [moved, left]).map(&:disposed?).inspect}")
  (kids + [moved, left]).each { |k| k.dispose unless k.disposed? }

end


# The scene elements: what a script reads back from a fresh object, what a
# setter leaves behind, and which of the shared helpers respond. Everything is
# read through the getters, so a ported class that returns a different default
# shows up as a diff rather than as a wrong picture much later.
def dump_element(name, *args)
  object = begin
    Object.const_get(name).new(*args)
  rescue Exception => e
    System.puts("SURFACE: probe #{name}.new #{e.class}: #{e.message}")
    return nil
  end
  System.puts("SURFACE: probe #{name}.new #{object.inspect.gsub(/0x\h+/, '0x')}")
  readers = object.methods.grep(/\A[a-z_]+\z/).sort - Object.new.methods
  readers.each do |reader|
    next if %i[dispose initialize initialize_copy inspect mark].include?(reader)
    System.puts("SURFACE: probe #{name}##{reader} #{attempt { describe(object.send(reader)) }}")
  end
  object
end

def dump_setters(name, object)
  return unless object
  [
    ["opacity", 128], ["z", 7], ["visible", false], ["zoom_x", 2], ["zoom_y", 0.5],
    ["angle", 45], ["mirror", true], ["bush_depth", 3], ["ox", 5], ["oy", 6],
    ["src_rect", Rect.new(1, 2, 3, 4)], ["tone", Tone.new(1, 2, 3, 4)],
  ].each do |method, value|
    next unless object.respond_to?("#{method}=")
    System.puts("SURFACE: probe #{name}##{method}= #{attempt { object.send("#{method}=", value); describe(object.send(method)) }}")
  end
end

def dump_bitmap_ops
  bitmap = begin
    Bitmap.new(8, 4)
  rescue Exception => e
    System.puts("SURFACE: probe Bitmap.new(8,4) #{e.class}: #{e.message}")
    return
  end
  System.puts("SURFACE: probe Bitmap.new(8,4) #{[bitmap.width, bitmap.height].inspect}")
  System.puts("SURFACE: probe Bitmap#rect #{attempt { describe(bitmap.rect) }}")
  System.puts("SURFACE: probe Bitmap#get_pixel #{attempt { c = bitmap.get_pixel(1, 1); [c.class.name, c.red, c.green, c.blue, c.alpha] }}")
  System.puts("SURFACE: probe Bitmap#set_pixel #{attempt { bitmap.set_pixel(1, 1, Color.new(10, 20, 30, 40)); c = bitmap.get_pixel(1, 1); [c.red, c.green, c.blue, c.alpha] }}")
  System.puts("SURFACE: probe Bitmap#set_pixel clamp #{attempt { bitmap.set_pixel(-1, 99, Color.new(255, 255, 255, 255)); true }}")
  System.puts("SURFACE: probe Bitmap#fill_rect #{attempt { bitmap.fill_rect(0, 0, 3, 2, Color.new(1, 2, 3, 4)); c = bitmap.get_pixel(2, 1); [c.red, c.green, c.blue, c.alpha] }}")
  System.puts("SURFACE: probe Bitmap#clear #{attempt { bitmap.clear; c = bitmap.get_pixel(1, 1); [c.red, c.green, c.blue, c.alpha] }}")
  System.puts("SURFACE: probe Bitmap#text_size #{attempt { describe(bitmap.text_size('Hi')) }}")
  other = Bitmap.new(4, 4)
  System.puts("SURFACE: probe Bitmap#blt self #{attempt { other.fill_rect(0, 0, 4, 4, Color.new(0, 100, 0, 128)); other.blt(0, 0, other, Rect.new(1, 1, 2, 2)); c = other.get_pixel(0, 0); [c.red, c.green, c.blue, c.alpha] }}")
  System.puts("SURFACE: probe Bitmap#stretch_blt #{attempt { other.stretch_blt(Rect.new(0, 0, 4, 4), other, Rect.new(0, 0, 2, 2)); c = other.get_pixel(3, 3); [c.red, c.green, c.blue, c.alpha] }}")
  System.puts("SURFACE: probe Bitmap#hue_change #{attempt { other.hue_change(90); true }}")
  System.puts("SURFACE: probe Bitmap#blur #{attempt { other.blur; true }}")
  System.puts("SURFACE: probe Bitmap#to_file #{attempt { other.to_file('/tmp/susanoo-surface-probe.png'); File.size('/tmp/susanoo-surface-probe.png') }}")
  System.puts("SURFACE: probe Bitmap#initialize_copy #{attempt { copy = other.clone; [copy.width, copy.height] }}")
  System.puts("SURFACE: probe Bitmap bad file #{attempt { Bitmap.new('/tmp/no-such-image.png') }}")
end

def dump_font
  font = Font.new
  System.puts("SURFACE: probe Font.new #{describe(font)}")
  System.puts("SURFACE: probe Font.new('Arial', 24) #{attempt { f = Font.new('Arial', 24); [f.name, f.size] }}")
  System.puts("SURFACE: probe Font.default_name #{attempt { describe(Font.default_name) }}")
  System.puts("SURFACE: probe Font.default_size #{attempt { describe(Font.default_size) }}")
  System.puts("SURFACE: probe Font.exist? #{attempt { describe(Font.exist?('Arial')) }}")
  System.puts("SURFACE: probe Font.exist? unknown #{attempt { describe(Font.exist?('NoSuchFontFace123')) }}")
  %i[name size bold italic outline shadow color].each do |attr|
    System.puts("SURFACE: probe Font##{attr} #{attempt { describe(font.send(attr)) }}")
    next unless font.respond_to?("#{attr}=")
    System.puts("SURFACE: probe Font##{attr}= #{attempt { value = attr == :color ? Color.new(1, 2, 3, 4) : (attr == :name ? 'Arial' : (attr == :size ? 32 : true)); font.send("#{attr}=", value); describe(font.send(attr)) }}")
  end
end


# Wave 7's surface: the file module, the Marshal override, HTTPLite with JSON,
# and Win32API. Nothing here touches the network: only what a wrong call says
# and what a right one returns.
def dump_files
  classes = %w[FileInt FileInt::Stat FileInt::Constants]
  classes.each do |name|
    begin
      dump_class(Object.const_get(name))
    rescue Exception => e
      System.puts("SURFACE: missing #{name} #{e.class}")
    end
  end
  System.puts("SURFACE: probe FileInt.new('x') #{attempt { FileInt.new('x') }}")
  System.puts("SURFACE: probe FileInt.open nofile #{attempt { FileInt.open('/tmp/no-such-file-xyz', 'r') }}")
  System.puts("SURFACE: probe load_data nofile #{attempt { load_data('/tmp/no-such-file-xyz') }}")
  System.puts("SURFACE: probe save_data #{attempt { save_data([1, 2, {a: :b}], '/tmp/susanoo-surface-save.bin'); File.size('/tmp/susanoo-surface-save.bin') }}")
  System.puts("SURFACE: probe load_data roundtrip #{attempt { describe(load_data('/tmp/susanoo-surface-save.bin')) }}")
  System.puts("SURFACE: probe Marshal.load bad #{attempt { Marshal.load('nonsense') }}")
  System.puts("SURFACE: probe f.write/read #{attempt {
    File.open('/tmp/susanoo-surface-io.txt', 'wb') { |f| f.write('abc'); f.write(123) }
    File.open('/tmp/susanoo-surface-io.txt', 'rb') { |f| [f.read, f.read(1), f.pos, f.eof?, f.size] } }}")
  System.puts("SURFACE: probe f.seek #{attempt {
    File.open('/tmp/susanoo-surface-io.txt', 'rb') { |f| f.seek(1); [f.read(2), f.pos]; } }}")
  System.puts("SURFACE: probe File.delete #{attempt { File.delete('/tmp/susanoo-surface-io.txt') }}")
end

def dump_http
  %w[HTTPLite HTTPLite::JSON].each do |name|
    begin
      dump_class(Object.const_get(name))
    rescue Exception => e
      System.puts("SURFACE: missing #{name} #{e.class}")
    end
  end
  System.puts("SURFACE: probe HTTPLite.get no network #{attempt { HTTPLite.get('http://127.0.0.1:1/nothing') }}")
  System.puts("SURFACE: probe HTTPLite.get bad url #{attempt { HTTPLite.get('not a url') }}")
  System.puts("SURFACE: probe HTTPLite.post bad #{attempt { HTTPLite.post('http://127.0.0.1:1/', 'a=b') }}")
end

def dump_win32api
  dump_class(Win32API) rescue System.puts("SURFACE: missing Win32API #{$!.class}")
  System.puts("SURFACE: probe Win32API.new('libc.so.6', 'strlen', 'p', 'i') #{attempt { Win32API.new('libc.so.6', 'strlen', 'p', 'i') }}")
  System.puts("SURFACE: probe Win32API.new() #{attempt { Win32API.new }}")
  System.puts("SURFACE: probe Win32API.new 1 arg #{attempt { Win32API.new('c') }}")
  api = begin
    Win32API.new('libc.so.6', 'strlen', 'p', 'i')
  rescue Exception
    nil
  end
  if api
    System.puts("SURFACE: probe Win32API#call #{attempt { api.call('abcdef') }}")
    System.puts("SURFACE: probe Win32API#call argc #{attempt { api.call }}")
    System.puts("SURFACE: probe Win32API missing symbol #{attempt { Win32API.new('libc.so.6', 'no_such_symbol_xyz', 'p', 'i').call('x') }}")
  end
end


# Wave 8's surface: the engine's own module, the configuration module, the
# Kernel methods it adds and String#to_utf8. Volatile values (a machine path, a
# CPU count) are printed as they come; the baseline is per machine.
def dump_engine_module
  [System, CFG, Kernel, String].each do |mod|
    begin
      dump_class(mod)
    rescue Exception => e
      System.puts("SURFACE: missing #{mod} #{e.class}: #{e.message}")
    end
  end
  System.puts("SURFACE: probe System.platform #{attempt { System.platform }}")
  System.puts("SURFACE: probe System.data_directory #{attempt { System.data_directory.to_s.sub(%r{/tmp/[^/]+}, '<xdg>') }}")
  System.puts("SURFACE: probe System.window_title #{attempt { System.window_title }}")
  # The rename is queued to the window loop, so a re-read answers with whichever
  # of the two the schedule produced; probe the setter's own return value only.
  System.puts("SURFACE: probe System.window_title= #{attempt { System.window_title = 'surface probe' }}")
  System.puts("SURFACE: probe System.file_exist? yes #{attempt { System.file_exist?('Data/Scripts.rxdata') }}")
  System.puts("SURFACE: probe System.file_exist? no #{attempt { System.file_exist?('Data/no-such-file-xyz') }}")
  System.puts("SURFACE: probe System.user_language #{attempt { System.user_language }}")
  System.puts("SURFACE: probe System.user_name #{attempt { System.user_name }}")
  System.puts("SURFACE: probe System.game_title #{attempt { System.game_title }}")
  System.puts("SURFACE: probe System.nproc #{attempt { System.nproc }}")
  System.puts("SURFACE: probe System.memory #{attempt { System.memory }}")
  System.puts("SURFACE: probe System.power_state #{attempt { System.power_state }}")
  System.puts("SURFACE: probe System.delta #{attempt { System.delta.class.to_s }}")
  System.puts("SURFACE: probe System.is_linux? #{attempt { System.is_linux? }}")
  System.puts("SURFACE: probe System.is_windows? #{attempt { System.is_windows? }}")
  System.puts("SURFACE: probe System.is_mac? #{attempt { System.is_mac? }}")
  System.puts("SURFACE: probe System.desensitize #{attempt { System.desensitize('abcd') }}")
  System.puts("SURFACE: probe System.parse_csv #{attempt { System.parse_csv("a,b\n1,2\n") }}")
  System.puts("SURFACE: probe System.mount no-such #{attempt { System.mount('/tmp/no-such-root-xyz') }}")
  System.puts("SURFACE: probe System.unmount unknown #{attempt { System.unmount('/tmp/no-such-root-xyz') }}")
  System.puts("SURFACE: probe System.reload_cache #{attempt { System.reload_cache }}")
  System.puts("SURFACE: probe System.VERSION #{attempt { System::VERSION.to_s.split('/').first }}")
  System.puts("SURFACE: probe CFG missing key #{attempt { CFG['no_such_setting_xyz'].inspect }}")
  System.puts("SURFACE: probe CFG keys #{attempt { CFG.to_hash.keys.map(&:to_s).sort.join(',') }}")
  System.puts("SURFACE: probe CFG rgss_version #{attempt { CFG['rgss_version'].inspect }}")
  System.puts("SURFACE: probe CFG set/get #{attempt { CFG['surface_probe'] = 42; CFG['surface_probe'] }}")
  System.puts("SURFACE: probe CFG [] arity #{attempt { CFG[] }}")
  System.puts("SURFACE: probe String#to_utf8 ok #{attempt { 'abc'.to_utf8 }}")
  System.puts("SURFACE: probe String#to_utf8 invalid #{attempt { "\xff\xfe".b.to_utf8 }}")
  System.puts("SURFACE: probe String#to_utf8! #{attempt { s = "\xff".b; s.to_utf8!; s }}")
  System.puts("SURFACE: probe globals #{[defined?(MKXP), defined?(DEBUG), defined?(TEST), defined?(BTEST)].inspect}")
end


# Waves 2 and 3: the Audio and Input modules and the Graphics module, read
# without starting anything (no playback, no frame clock, no window change).
def dump_audio_input_graphics
  System.puts("SURFACE: probe Graphics.frame_rate #{attempt { Graphics.frame_rate }}")
  System.puts("SURFACE: probe Graphics.width/height #{attempt { [Graphics.width, Graphics.height] }}")
  System.puts("SURFACE: probe Graphics.frame_count #{attempt { Graphics.frame_count.class.to_s }}")
  System.puts("SURFACE: probe Graphics.brightness #{attempt { Graphics.brightness }}")
  System.puts("SURFACE: probe Graphics.brightness= #{attempt { Graphics.brightness = 300; Graphics.brightness }}")
  System.puts("SURFACE: probe Graphics.brightness= clamp #{attempt { Graphics.brightness = -10; Graphics.brightness }}")
  System.puts("SURFACE: probe Graphics.frame_rate= #{attempt { Graphics.frame_rate = 40; Graphics.frame_rate }}")
  System.puts("SURFACE: probe Graphics.average_frame_rate #{attempt { Graphics.average_frame_rate.class.to_s }}")
  System.puts("SURFACE: probe Graphics.delta #{attempt { Graphics.delta.class.to_s }}")
  System.puts("SURFACE: probe Graphics.update(2) #{attempt { Graphics.update(2) }}")
  System.puts("SURFACE: probe Input.dir4 #{attempt { Input.dir4 }}")
  System.puts("SURFACE: probe Input.dir8 #{attempt { Input.dir8 }}")
  System.puts("SURFACE: probe Input.press? #{attempt { [Input.press?(:DOWN), Input.press?(Input::DOWN), Input.press?(2)] }}")
  System.puts("SURFACE: probe Input.trigger? #{attempt { Input.trigger?(:DOWN) }}")
  System.puts("SURFACE: probe Input.repeat? #{attempt { Input.repeat?(:DOWN) }}")
  System.puts("SURFACE: probe Input.press? bad #{attempt { Input.press?(:NO_SUCH_KEY) }}")
  System.puts("SURFACE: probe Input.update #{attempt { Input.update }}")
  System.puts("SURFACE: probe Input constants #{attempt { [Input::DOWN, Input::LEFT, Input::RIGHT, Input::UP, Input::A, Input::B, Input::C, Input::X, Input::Y, Input::Z, Input::L, Input::R, Input::SHIFT, Input::CTRL, Input::ALT, Input::F5, Input::F6, Input::F7, Input::F8, Input::F9].inspect }}")
  System.puts("SURFACE: probe Audio.bgm_pos #{attempt { Audio.bgm_pos }}")
  System.puts("SURFACE: probe Audio.bgm_play missing #{attempt { Audio.bgm_play('Audio/BGM/no-such-file-xyz') }}")
  System.puts("SURFACE: probe Audio.bgs_play missing #{attempt { Audio.bgs_play('Audio/BGS/no-such-file-xyz') }}")
  System.puts("SURFACE: probe Audio.se_play missing #{attempt { Audio.se_play('Audio/SE/no-such-file-xyz') }}")
  System.puts("SURFACE: probe Audio.me_play missing #{attempt { Audio.me_play('Audio/ME/no-such-file-xyz') }}")
  System.puts("SURFACE: probe Audio.bgm_play arity #{attempt { Audio.bgm_play }}")
  System.puts("SURFACE: probe Audio.setup_midi #{attempt { Audio.setup_midi.class.to_s }}")
  System.puts("SURFACE: probe Audio.bgm_stop #{attempt { Audio.bgm_stop }}")
end

begin
  System.puts("SURFACE: begin rgss=#{defined?(RGSS_VERSION) ? '1' : 'other'}")
  CLASSES.each do |name|
    begin
      dump_class(Object.const_get(name))
    rescue Exception => e
      System.puts("SURFACE: missing #{name} #{e.class}: #{e.message}")
    end
  end
  dump_colours
  dump_table
  dump_dispose
  dump_dispose_cascade
  sprite = dump_element("Sprite")
  dump_setters("Sprite", sprite)
  viewport = dump_element("Viewport")
  dump_setters("Viewport", viewport)
  dump_element("Plane")
  dump_element("Window", 0, 0, 96, 64)
  dump_element("Tilemap")
  dump_bitmap_ops
  dump_font
  dump_files
  dump_http
  dump_win32api
  dump_engine_module
  dump_audio_input_graphics
  System.puts("SURFACE: end")
rescue Exception => e
  System.puts("SURFACE: fatal #{e.class}: #{e.message}")
ensure
  wait(Graphics.frame_rate * 2) rescue nil
  exit
end
