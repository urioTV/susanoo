# wasmtime AOT probe for the CRuby WASI module

`wtprobe compile <in.wasm> <out.cwasm>` precompiles the module with Cranelift;
`wtprobe run <out.cwasm> <ruby args>` runs it with WASI preview 1.

Measured 2026-12-09 with the pinned CRuby 3.4.1 `wasm32-wasi` module
(`ruby/ruby.wasm` 2.10.1, `bin/ruby`, 34.7 MB) and `/tmp/bench.rb`
(3M-iteration integer loop plus 200k string joins):

| Runtime | Where | Benchmark |
|---|---|---|
| native CRuby 3.4 (nixpkgs) | host x86_64 | 85 ms |
| wasmtime 51 CLI, AOT | host x86_64 | 254 ms |
| this probe (wasmtime 36), AOT | Android emulator x86_64 | 230 ms, module load 4 ms |
| wasmi 2 interpreter (`../wasm-rust-host`) | host | ~10x slower than V8 on the frame fixture |

On-device precompilation took 24.6 s on the emulator and the `.cwasm` is 64 MB,
so the product precompiles per ABI at build time (`Config::target`) instead of
on the device. The interpreter is too slow for games; Cranelift AOT on Android
is the runtime choice.
