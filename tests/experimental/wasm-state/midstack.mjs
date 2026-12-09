// Why the *mid-stack* suspend (inside a WASI host call) is not possible with
// the prebuilt ruby.wasm binary, and what the failure looks like.
//
// The upstream build runs `wasm-opt --asyncify ... --pass-arg=asyncify-ignore-imports`
// (see the RbConfig blob embedded in the module, printed below). With that flag
// Binaryen inserts no "unwinding?" check after calls to imported host functions,
// so a host-initiated `asyncify_start_unwind` made from inside fd_write leaves the
// guest executing in the UNWINDING state until some function entry reaches the
// asyncify "unreachable" trap. It never saves a stack frame.
import fs from "node:fs";
import { WASI, File, OpenFile, ConsoleStdout } from "@bjorn3/browser_wasi_shim";
import { RubyVM } from "@ruby/wasm-wasi/dist/vm";

const WASM = process.env.RUBY_WASM ?? `${process.env.HOME}/.cache/susanoo-wasm-state/ruby+stdlib.wasm`;
const dec = new TextDecoder();
const enc = new TextEncoder();
const EVAL = "rb-eval-string-protect: func(str: string) -> tuple<handle<rb-abi-value>, s32>";

const moduleBytes = fs.readFileSync(WASM);
const module = await WebAssembly.compile(moduleBytes);

const exportsOf = WebAssembly.Module.exports(module);
const importsOf = WebAssembly.Module.imports(module);
console.log(`[facts] wasm=${WASM} bytes=${moduleBytes.length}`);
console.log(`[facts] imports=${importsOf.length} exports=${exportsOf.length}`);
console.log(`[facts] asyncify exports: ${exportsOf.filter((e) => e.name.startsWith("asyncify")).map((e) => e.name).join(", ")}`);
const wasmText = moduleBytes.toString("latin1");
const flagAt = wasmText.indexOf("wasmoptflags");
console.log(`[facts] build flag: ${JSON.stringify(wasmText.slice(flagAt, flagAt + 120))}`);

const SCRIPT = 'STDOUT.sync = true\nputs "before"\nputs "SUSPEND-NOW"\nputs "after"\n';

const fds = [
  new OpenFile(new File([])),
  new ConsoleStdout((d) => process.stdout.write(dec.decode(d))),
  new ConsoleStdout((d) => process.stderr.write(dec.decode(d))),
];
const wasi = new WASI([], [], fds, { debug: false });
let instance = null;
let paused = false;
let statePtr = 0;

const origFdWrite = wasi.wasiImport.fd_write.bind(wasi.wasiImport);
wasi.wasiImport.fd_write = (fd, iovsPtr, iovsLen, nwrittenPtr) => {
  const ret = origFdWrite(fd, iovsPtr, iovsLen, nwrittenPtr);
  if (!paused && fd === 1) {
    const mem = new Uint8Array(instance.exports.memory.buffer);
    const dv = new DataView(mem.buffer);
    let text = "";
    for (let i = 0; i < iovsLen; i++) {
      const p = iovsPtr + i * 8;
      const buf = dv.getUint32(p, true);
      const len = dv.getUint32(p + 4, true);
      text += dec.decode(mem.subarray(buf, buf + len));
    }
    if (text.includes("SUSPEND-NOW")) {
      paused = true;
      instance.exports.asyncify_start_unwind(statePtr);
      console.log(`[probe] host requested an unwind from inside fd_write (state=${instance.exports.asyncify_get_state()})`);
    }
  }
  return ret;
};

const vm = new RubyVM();
const imports = { wasi_snapshot_preview1: wasi.wasiImport };
vm.addToImports(imports);
instance = await WebAssembly.instantiate(module, imports);
await vm.setInstance(instance);
wasi.initialize(instance);
vm.initialize(["ruby.wasm", "-EUTF-8", "-e_=0"]);

statePtr = instance.exports.cabi_realloc(0, 0, 8, 8 + 1024 * 1024);
const dv0 = new DataView(instance.exports.memory.buffer);
dv0.setUint32(statePtr, statePtr + 8, true);
dv0.setUint32(statePtr + 4, statePtr + 8 + 1024 * 1024, true);

const src = enc.encode(SCRIPT);
const srcPtr = instance.exports.cabi_realloc(0, 0, 1, src.length);
new Uint8Array(instance.exports.memory.buffer).set(src, srcPtr);

try {
  instance.exports[EVAL](srcPtr, src.length);
  console.log("[probe] eval returned normally (unexpected)");
} catch (e) {
  const frames = String(e.stack)
    .split("\n")
    .filter((l) => l.includes("wasm-function"))
    .slice(0, 6);
  console.log(`[probe] trap: ${e.name}: ${e.message}`);
  for (const f of frames) console.log(`[probe]   ${f.trim()}`);
}
const dv = new DataView(instance.exports.memory.buffer);
console.log(`[probe] asyncify_state=${instance.exports.asyncify_get_state()}`);
console.log(`[probe] asyncify saved stack bytes=${dv.getUint32(statePtr, true) - (statePtr + 8)}`);
