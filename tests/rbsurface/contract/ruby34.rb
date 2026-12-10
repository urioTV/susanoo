# Ruby 3.1 vs 3.4 probe behind tests/rbsurface/wasm-contract.txt's ruby34 lines.
# Run on both interpreters and diff: ruby tests/rbsurface/contract/ruby34.rb
# (native: runtime/ruby-host/install/bin/ruby, Ruby 3.1; nixpkgs#ruby_3_4).
def show(k, v) = puts("#{k} #{v.inspect}")
show "ruby", RUBY_VERSION
%i[taint tainted? trust untaint untrust untrusted? =~].each do |m|
  show "Kernel##{m}", Kernel.method_defined?(m) || Kernel.private_method_defined?(m)
end
%i[dedup dup byteindex bytesplice append_as_bytes].each do |m|
  show "String##{m}", String.method_defined?(m)
end
show "String.new.parameters", String.method(:new).parameters
show "Kernel.Integer.parameters", Kernel.method(:Integer).parameters
show "Kernel.syscall.arity", Kernel.method(:syscall).arity
begin; Object.new.foo; rescue NoMethodError => e; show "nomethod", e.message.sub(/0x\h+/, "ADDR"); end
class Font; end
begin; Font.new.dispose; rescue NoMethodError => e; show "nomethod_font", e.message.sub(/0x\h+/, "ADDR"); end
begin; Font.new.dispose; rescue NoMethodError => e; show "nomethod_font_nil", e.message; end
show "File.delete ok?", File.respond_to?(:delete)
begin; Dir.tmpdir rescue nil; end
show "Kernel#frozen string literal", "".frozen?
show "Kernel.singleton syscall params", Kernel.singleton_class.instance_method(:syscall).parameters
show "Kernel.singleton Integer params", Kernel.singleton_class.instance_method(:Integer).parameters
show "String.singleton new params", String.singleton_class.instance_method(:new).parameters
show "String.new arity", String.singleton_class.instance_method(:new).arity
show "Kernel.singleton Integer arity", Kernel.singleton_class.instance_method(:Integer).arity
show "String.singleton_methods(false) has new", String.singleton_methods(false).include?(:new)
show "String.instance_methods(false) has dup", String.instance_methods(false).include?(:dup)
show "Kernel.singleton_methods(false) has syscall", Kernel.singleton_methods(false).include?(:syscall)
show "Kernel.instance_method(:syscall).arity(private)", (Kernel.private_instance_methods(false).include?(:syscall))
show "Kernel.singleton_method syscall arity", Kernel.method(:syscall).arity
show "Kernel.singleton_method syscall arity(2)", (Kernel.singleton_class.instance_method(:syscall).arity)
show "Integer arity via singleton", Kernel.singleton_class.instance_method(:Integer).arity
show "String#byterindex", String.method_defined?(:byterindex)
show "String#byteindex", String.method_defined?(:byteindex)
