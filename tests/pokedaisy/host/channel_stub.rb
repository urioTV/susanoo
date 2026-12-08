# A synthetic SusanooCompanionChannel for host runs: the core's channel does not run here, so this stands in for it with
# the same things the fixture uses (protocol, publish, take_action, take_request, answer_request) and the same rules the
# real one applies - a pick is only answered while the context it is asked with is the one last published (battle, menu,
# battler, menu entry), and a request is handed out once and answered once, by the id it was taken with.
#
# The picks a run makes are scripted per menu, one per menu entry (menu_id): the command window's FIGHT (0), a BACK out
# of the fight window, FIGHT again, then the second move (1). That is what tapping the panel does on the device.
# FIXTURE_CHANNEL_PICKS=0 keeps the picks out (a run that checks the requests only leaves the battle to the keys).
#
# The requests a run makes are scripted by frame (REQUESTS, or FIELD_REQUESTS with FIXTURE_REQUEST_SCRIPT=field): the
# host's SAVE NOW tap or a QUICK MENU field action, queued at a frame, taken by the preload on that frame and answered at
# once. What the answer was, and what the data folder held when it was given, goes to FIXTURE_REQUEST_LOG - so a check can
# tell a save from a refusal, and a field action from one the preload refused off the field.
#
# Every publish and every answered or refused pick is one JSON line in FIXTURE_CHANNEL_LOG; every published snapshot's
# JSON goes to FIXTURE_SNAP in the shape host/run.rb writes from the mailbox, so the same checks read either one.
require "digest"
require "json"

module SusanooCompanionChannel
  PROTOCOL = 1

  SCRIPT = {
    "command" => [{ kind: :action, index: 0 }, { kind: :action, index: 0 }],
    "fight" => [{ kind: :back, index: nil }, { kind: :fight, index: 1 }],
  }.freeze

  # SusanooCompanionChannel's request codes (the channel's, not the game's answers): SAVE and the seven field actions.
  REQUEST_SAVE = 1
  CODES = [1, 2, 3, 4, 5, 6, 7, 8].freeze # SAVE, HEAL, PC, FLY, FLASH, REPEL, BIKE, ROD

  # The host's SAVE requests, by the frame they are queued at (the runner's timeline: Graphics.frame_count). The three
  # are the states the preload's field_free? judges: the menu (X) is open, the battle is running, and the field is free
  # again after it (before the A key's own save at frame 700). Only the last one may be saved.
  REQUESTS = [
    { "frame" => 420, "request" => REQUEST_SAVE, "arg" => 0, "state" => "menu open" },
    { "frame" => 520, "request" => REQUEST_SAVE, "arg" => 0, "state" => "in battle" },
    { "frame" => 680, "request" => REQUEST_SAVE, "arg" => 0, "state" => "on the field" },
  ].freeze

  # The field-action run's requests (FIXTURE_REQUEST_SCRIPT=field): every code, three times, in the same three states -
  # the menu open (X at frame 400, B at 460), the battle running (C at 500, the turn's keys up to 550) and the field free
  # after it (before the A key's save at frame 700). One code a frame: the preload takes one request a tick, so a block of
  # eight is taken inside its state. Off the field nothing may run (-1 NOT_NOW, no marker); on it every code answers 0 and
  # the game's own routine logs PKFIX: FIELD <ACTION>.
  FIELD_BLOCKS = [[420, "menu open"], [510, "in battle"], [600, "on the field"]].freeze
  FIELD_REQUESTS = FIELD_BLOCKS.flat_map do |frame, state|
    CODES.each_with_index.map { |code, i| { "frame" => frame + i, "request" => code, "arg" => 0, "state" => state } }
  end.freeze

  class << self
    def protocol
      PROTOCOL
    end

    def publish(data, protocol, frame, battle_id, menu, battler, menu_id)
      @presented = { "battle_id" => battle_id, "menu" => menu.to_s, "battler" => battler, "menu_id" => menu_id }
      log("publish", @presented.merge("protocol" => protocol, "bytes" => data.to_s.bytesize))
      snapshot(frame, data)
      nil
    end

    # The pick for this menu entry, once; nil after that, and nil for any context the last publish did not name.
    def take_action(frame, battle_id, menu, battler, menu_id)
      return nil unless picks?
      shown = @presented
      if shown.nil? || shown["battle_id"] != battle_id || shown["menu"] != menu.to_s ||
         shown["battler"] != battler || shown["menu_id"] != menu_id
        # The preload asks every frame, the field and the battle's end included (no battle, no menu): only an ask that
        # claims a menu, for a context the host never showed, is worth a line - that one would be a bug in the fixture.
        if shown && !menu.to_s.empty?
          log("refused", "battle_id" => battle_id, "menu" => menu.to_s, "battler" => battler, "menu_id" => menu_id,
                         "presented" => shown)
        end
        return nil
      end
      entry = [menu.to_s, menu_id]
      return nil if (@answered ||= {}).key?(entry)
      queue = SCRIPT[menu.to_s] || []
      pick = queue[(@served ||= Hash.new(0))[menu.to_s]]
      return nil unless pick
      @served[menu.to_s] += 1
      @answered[entry] = true
      log("serve", "kind" => pick[:kind].to_s, "index" => pick[:index], "menu" => menu.to_s, "menu_id" => menu_id)
      { kind: pick[:kind], index: pick[:index] }
    end

    # The request the host has queued by now, or nil: [id, request, arg]. One at a time, taken once, as the core hands
    # them out; nothing is held over, since the game answers every one it takes.
    def take_request
      return nil unless @taken.nil?
      script = requests[@requested || 0]
      return nil if script.nil? || Graphics.frame_count < script["frame"]
      @requested = (@requested || 0) + 1
      @request_ids = (@request_ids || 0) + 1
      @taken = { "id" => @request_ids, "frame" => Graphics.frame_count, "request" => script["request"],
                 "arg" => script["arg"], "state" => script["state"] }
      request_log("request", @taken)
      [@request_ids, script["request"], script["arg"]]
    end

    # The game's answer for the id it took: 0 OK, -1 NOT_NOW, -2 UNSUPPORTED, -3 FAILED. -4 is the core's own and is
    # refused here as the channel refuses it; so is an id that was not taken, or was answered already.
    def answer_request(id, code)
      taken = @taken
      if taken.nil? || taken["id"] != id || ![-1, 0, -2, -3].include?(code)
        request_log("answer_refused", "id" => id, "code" => code, "taken" => taken && taken["id"])
        return false
      end
      @taken = nil
      request_log("answer", taken.merge("answer_frame" => Graphics.frame_count, "code" => code, "save" => save_files))
      true
    end

    private

    # The requests this run queues: the SAVE ones (the SAVE NOW run), or every code in all three states (the field-action
    # run, FIXTURE_REQUEST_SCRIPT=field).
    def requests
      @requests ||= ENV["FIXTURE_REQUEST_SCRIPT"] == "field" ? FIELD_REQUESTS : REQUESTS
    end

    # Whether the scripted picks answer. The request run turns them off, so its battle is the key-driven one of run A.
    def picks?
      @picks = ENV["FIXTURE_CHANNEL_PICKS"] != "0" if @picks.nil?
      @picks
    end

    # The game's data folder as it stands: the files a save could have written, each with its bytes, its SHA-256 and (for
    # a Marshal save, which is the fixture's) the state a reload would read. Empty when nothing has been written.
    def save_files
      Dir.glob(File.join(System.data_directory, "**", "*")).select { |path| File.file?(path) }.sort.map do |path|
        bytes = File.binread(path)
        entry = { "file" => path.delete_prefix("#{System.data_directory}/"), "bytes" => bytes.bytesize,
                  "sha256" => Digest::SHA256.hexdigest(bytes) }
        state = begin
          Marshal.load(bytes)
        rescue Exception
          nil
        end
        if state.is_a?(Hash)
          entry["state"] = { "x" => state["x"], "y" => state["y"], "money" => state["money"],
                             "frames" => state["frames"], "party" => state["party"] }
        end
        entry
      end
    end

    def log(event, fields)
      path = ENV["FIXTURE_CHANNEL_LOG"]
      return unless path
      File.open(path, "a") { |f| f.puts(JSON.generate({ "event" => event }.merge(fields))) }
    end

    def request_log(event, fields)
      path = ENV["FIXTURE_REQUEST_LOG"]
      return unless path
      File.open(path, "a") { |f| f.puts(JSON.generate({ "event" => event }.merge(fields))) }
    end

    def snapshot(frame, data)
      path = ENV["FIXTURE_SNAP"]
      return unless path
      File.open(path, "a") { |f| f.puts(JSON.generate({ "frame" => frame, "json" => data.to_s })) }
    end
  end
end
