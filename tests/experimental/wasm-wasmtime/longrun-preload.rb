# A host-style per-frame hook. The alias fallback deliberately reproduces the
# Ruby wrapper whose machine stack grew on every CRuby/WASI frame boundary.
$wasm_longrun_ticks = 0

module Graphics
  if respond_to?(:__susanoo_after_update)
    __susanoo_after_update { $wasm_longrun_ticks += 1 }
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
