# Why the guest adds frames under a section (tests/runner/README.md, "What differs").
# Run on Ruby 3.1 and 3.4: the frames are the call site's, not the interpreter's.
module Kernel; public :eval; end
module Susanoo; module Guest; end; end
Susanoo::Guest.define_singleton_method("__run_scripts") do
  nil.eval("p [:caller0, caller(0).first(3)]; begin; raise 'boom'; rescue => e; p [:bt, e.backtrace]; end", nil, "000:Ops")
  p [:direct, "x"]
end
f = TOPLEVEL_BINDING.eval("Fiber.new { public; Susanoo::Guest.__run_scripts }")
f.resume
puts "--- direct from top"
o = Object.new
def o.run; eval("p [:top_caller0, caller(0).first(2)]", nil, "Sec:4"); end
o.run
