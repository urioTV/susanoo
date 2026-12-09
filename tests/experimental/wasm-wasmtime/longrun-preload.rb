# A host-style per-frame hook. The alias fallback deliberately reproduces the
# Ruby wrapper whose machine stack grew on every CRuby/WASI frame boundary.
$wasm_longrun_ticks = 0
$wasm_longrun_stack = nil

module Graphics
  if respond_to?(:__susanoo_after_update)
    __susanoo_after_update do
      $wasm_longrun_ticks += 1
      stack = Susanoo::Guest.__stack_pointer
      $wasm_longrun_stack ||= stack
      raise "stack crept by #{stack - $wasm_longrun_stack} bytes" if (stack - $wasm_longrun_stack).abs > 1024
    end
  else
    class << self
      alias_method :__wasm_longrun_update, :update

      def update(*args)
        result = __wasm_longrun_update(*args)
        $wasm_longrun_ticks += 1
        result
      end
    end
  end
end
