# sentinel: RUNNER: end dispose
# The disposal state of the scene elements, as a script can see it: the
# `disposed?` flag, a viewport disposing the children it holds (RGSS1's
# cascade), a child leaving its viewport, and disposing an object twice.
#
# This case is the referee of the wave that moves a disposable element's own
# state and a viewport's child list into Rust (docs/cpp-free.md, "What is left",
# step 2): the flag, the registry `Graphics.reset` walks and the RGSS1 cascade
# plan are the host's (`susanoo-scene/src/disposable.rs`, its `scene.rs`), and
# the engine's `Disposable` and `ViewportElement` forward to them. Every fact
# below is one the C++ engine produced, so a change in it is a change in
# behaviour, not in implementation.
#
# The facts up to `dispose.allocated` were recorded with the C++ engine, before
# the move, and are byte-identical after it. The three `dispose.reset.*` facts
# were added with the move, to pin the registry the C++ kept as an intrusive
# list (`Graphics::reset` walked it and disposed every live `Disposable`); their
# values are the ones that path produced, and `reset.rb` pins that a Reset runs
# `Graphics.reset` at all.
#
# Nothing here draws: the case is about lifetime only, so it needs no frame and
# no picture (the pixel referees are `sprites.rb`, `windows.rb`, `tilemap.rb`).
#
# Facts recorded here:
#   dispose.children       a viewport's children are alive while it is
#   dispose.cascade        disposing a viewport disposes the Sprite, Plane and
#                          Window it holds, in RGSS1
#   dispose.screen         an element with no viewport outlives other viewports
#   dispose.left           a child that left its viewport (viewport = nil) is
#                          not disposed with it, and names no viewport
#   dispose.moved          a child moved to another viewport goes with the new
#                          one only: the old one no longer holds it
#   dispose.twice          a second dispose is a no-op: the viewport and its
#                          child answer `disposed?` and raise nothing
#   dispose.child_after    disposing a child whose viewport is already disposed
#                          is a no-op too
#   dispose.allocated      an object with no engine object (`Sprite.allocate`)
#                          answers `disposed?` true
#   dispose.reset.before   the elements a Reset finds are alive when it is raised
#   dispose.reset.after    a Reset disposes every live element, whichever scene
#                          it is in: the registry `Graphics.reset` walks
#   dispose.reset.new      an element made after the reset is alive
CASE = {
  "sections" => [
    [1, "Dispose", <<~'RUBY']
      def show(label, value); System.puts("RUNNER: #{label} #{value.inspect}"); end

      # The Reset at the end of the first pass makes the runner run this
      # section again (see `reset.rb` for the loop itself), so every fact is
      # recorded once and the run then leaves the loop.
      $round = ($round || 0) + 1

      if $round == 1
        held = Viewport.new(0, 0, 64, 64)
        sprite = Sprite.new(held)
        plane = Plane.new(held)
        window = Window.new(held)
        show("dispose.children", [held.disposed?, sprite.disposed?, plane.disposed?, window.disposed?])
        held.dispose
        show("dispose.cascade", [held.disposed?, sprite.disposed?, plane.disposed?, window.disposed?])

        screen = Sprite.new
        other = Viewport.new(0, 0, 64, 64)
        other.dispose
        show("dispose.screen", [other.disposed?, screen.disposed?])
        screen.dispose

        left = Viewport.new(0, 0, 64, 64)
        stayed = Sprite.new(left)
        leaving = Sprite.new(left)
        leaving.viewport = nil
        left.dispose
        show("dispose.left", [stayed.disposed?, leaving.disposed?, leaving.viewport.nil?, left.disposed?])
        leaving.dispose

        first = Viewport.new(0, 0, 64, 64)
        second = Viewport.new(0, 0, 64, 64)
        moved = Sprite.new(first)
        moved.viewport = second
        first.dispose
        show("dispose.moved", [moved.disposed?, first.disposed?, second.disposed?])
        second.dispose
        show("dispose.moved_cascade", [moved.disposed?, second.disposed?])

        twice = Viewport.new(0, 0, 64, 64)
        child = Sprite.new(twice)
        twice.dispose
        twice.dispose
        child.dispose
        show("dispose.twice", [twice.disposed?, child.disposed?])

        gone = Viewport.new(0, 0, 64, 64)
        late = Sprite.new(gone)
        gone.dispose
        late.dispose
        show("dispose.child_after", [gone.disposed?, late.disposed?])

        show("dispose.allocated", [Sprite.allocate.disposed?, Plane.allocate.disposed?])

        $ticking = Sprite.new
        $held = Viewport.new(0, 0, 64, 64)
        $held_child = Sprite.new($held)
        show("dispose.reset.before", [$ticking.disposed?, $held.disposed?, $held_child.disposed?])
        raise Reset
      end

      show("dispose.reset.after", [$ticking.disposed?, $held.disposed?, $held_child.disposed?])
      show("dispose.reset.new", Sprite.new.disposed?)
      System.puts("RUNNER: end dispose")
      exit
    RUBY
  ]
}
