# Full RGSS runner smoke test, identical on all three RGSS versions.
require 'zlib'
require 'digest'
require 'json'
raise 'broken JSON' unless JSON.parse(JSON.generate({'rgss' => 3})) == {'rgss' => 3}
raise 'broken zlib' unless Zlib::Inflate.inflate(Zlib::Deflate.deflate('rgss')) == 'rgss'
raise 'broken digest' unless Digest::SHA256.hexdigest('') == 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855'

# A top-level `def` must be callable with an implicit receiver, as
# Infinite Fusion's Main calls load_scripts_from_folder (RGSS1 evaluates
# sections with self == nil), and public, as its GenOneStyle#dispose is.
def wasm_top_level_helper = :top
raise 'top-level def not on Object' unless wasm_top_level_helper == :top && Object.new.wasm_top_level_helper == :top

# Ruby 3.1 names RGSS games still use (mkxp-z ships 3.1; the guest is 3.4).
raise 'File.exists?' unless File.exists?('Game.ini') && !File.exists?('nope') && Dir.exists?('Data')
raise 'Fixnum' unless 1.is_a?(Fixnum) && Bignum == Integer
raise 'taint' unless 'x'.taint == 'x' && !'x'.tainted?

sprite = Sprite.new
sprite.bitmap = Bitmap.new(24, 24)
sprite.bitmap.fill_rect(0, 0, 24, 24, Color.new(220, 20, 10))
Audio.se_play('Audio/SE/smoke')

# Step through a fiber created by the game rather than just the root game
# fiber. It must resume inside Graphics.update, not from its beginning.
frames = []
input = []
Fiber.new do
  12.times do |index|
    if defined?(WASM_SMOKE)
      raise 'missing protocol' unless SusanooCompanionChannel.protocol == 1
      raise 'publish refused' unless SusanooCompanionChannel.publish('{"party":[]}', 1, index, nil, nil, nil, nil)
      request = SusanooCompanionChannel.take_request
      if index == 1
        id, code, arg = request
        raise 'bad companion request' unless code == 4 && arg == 17
        raise 'answer refused' unless SusanooCompanionChannel.answer_request(id, 0)
      else
        raise 'unexpected companion request' if request
      end
    end
    Input.update
    input << Input.press?(Input::C)
    sprite.x = index * 4
    Graphics.update
    frames << sprite.x
  end
end.resume
raise 'wrong frame continuation' unless frames == (0...12).map { |i| i * 4 }
raise 'wrong input sequence' unless input == [false, true, true] + [false] * 9

# Stock RGSS naming, with the usual File.open / Marshal save pattern.
slot = 'Save1.' + File.extname(Dir.glob('Data/Scripts.*').fetch(0)).delete_prefix('.')
File.open(slot, 'wb') { |io| Marshal.dump(frames, io) }
raise 'save not visible' unless Dir.glob("Save*.#{File.extname(slot).delete_prefix('.')}") == [slot]
raise 'wrong ordinary save' unless File.open(slot, 'rb') { |io| Marshal.load(io) } == frames
