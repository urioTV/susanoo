// Host-only feasibility probe for real cross-process Susanoo state.
//
// It runs the real CRuby 3.4 WASI reactor published by the upstream
// ruby/ruby.wasm project (npm @ruby/3.4-wasm-wasi), stops Ruby at the
// host<->Ruby call boundary (rb-eval-string-protect returning) while a Ruby
// Fiber continuation, a class instance, a global array and the VM heap are
// live, copies the whole guest linear memory, restores it into a brand-new
// WebAssembly instance in a *fresh process* and continues the same program.
//
// Modes (one process each):
//   control    stage 1 + 2 + 3 in one process (the reference)
//   snapshot1  stage 1, then dump snapshot-1
//   resume2    restore snapshot-1, run stage 2, then dump snapshot-2
//   resume3    restore snapshot-2, run stage 3
//
// No Ruby object is serialised (no Marshal, no JSON of game state): the only
// state written out is raw guest linear memory plus a small description of it.
import fs from "node:fs";
import crypto from "node:crypto";
import { WASI, File, OpenFile, ConsoleStdout } from "@bjorn3/browser_wasi_shim";
import { RubyVM } from "@ruby/wasm-wasi/dist/vm";

const WASM = process.env.RUBY_WASM ?? `${process.env.HOME}/.cache/susanoo-wasm-state/ruby+stdlib.wasm`;
const DIR = process.env.SPIKE_DIR ?? "/tmp/susanoo-wasm-state/out";
const mode = process.argv[2] ?? "control";
fs.mkdirSync(DIR, { recursive: true });

const enc = new TextEncoder();
const dec = new TextDecoder();
const EVAL = "rb-eval-string-protect: func(str: string) -> tuple<handle<rb-abi-value>, s32>";

// The Ruby program. Stage 1 leaves a live Fiber continuation ($fib), an
// object, a global array and several method frames of VM state behind before
// the host call returns. Stages 2 and 3 force a full GC and then continue.
const STAGE = {
  1: `
STDOUT.sync = true
puts "ruby=#{RUBY_VERSION} platform=#{RUBY_PLATFORM}"
class Counter
  def initialize(n)
    @n = n
  end
  def add(k)
    @n += k
  end
  def value
    @n
  end
end
$counter = Counter.new(10)
$items = [1, 2, 3]
$fib = Fiber.new do |seed|
  acc = seed
  loop do
    acc += 1
    x = Fiber.yield(acc)
    acc += x
  end
end
def deep(n)
  n.zero? ? 0 : deep(n - 1) + 1
end
puts "stage1 counter=#{$counter.add(5)} deep=#{deep(40)}"
puts "stage1 fib=#{$fib.resume(0)}"
`,
  2: `
GC.start
def deep2(n)
  n.zero? ? 0 : deep2(n - 1) + 2
end
puts "stage2 fib=#{$fib.resume(3)} deep=#{deep2(40)}"
$items << 4
puts "stage2 items=#{$items.inspect} counter=#{$counter.add(7)}"
`,
  3: `
GC.start
puts "stage3 fib=#{$fib.resume(1)} sum=#{$items.sum} counter=#{$counter.value}"
puts "done"
`,
};

const stdoutChunks = [];
const fds = [
  new OpenFile(new File([])),
  new ConsoleStdout((d) => {
    const s = dec.decode(d);
    stdoutChunks.push(s);
    process.stdout.write(s);
  }),
  new ConsoleStdout((d) => process.stderr.write(dec.decode(d))),
];

const wasi = new WASI([], [], fds, { debug: false });
let instance = null;
let moduleInfo = null;
let rubyLine = null;

async function freshInstance({ initRuby }) {
  const module = await WebAssembly.compile(fs.readFileSync(WASM));
  moduleInfo = {
    imports: WebAssembly.Module.imports(module).length,
    exports: WebAssembly.Module.exports(module).length,
  };
  const vm = new RubyVM();
  const imports = { wasi_snapshot_preview1: wasi.wasiImport };
  vm.addToImports(imports);
  const inst = await WebAssembly.instantiate(module, imports);
  instance = inst;
  await vm.setInstance(inst);
  // Reactor constructors (wasi-vfs runtime). Runs before a memory restore, so
  // the restored image (taken after the same step) is what actually counts.
  wasi.initialize(inst);
  if (initRuby) vm.initialize(["ruby.wasm", "-EUTF-8", "-e_=0"]);
  return { vm, inst };
}

function alloc(len, align = 8) {
  const p = instance.exports.cabi_realloc(0, 0, align, len);
  if (!p) throw new Error("cabi_realloc returned 0");
  return p;
}

// Call the same canonical-ABI export the JS binding uses. A Ruby-level
// exception is reported through the ABI's status word, not thrown.
function evalRuby(source) {
  const bytes = enc.encode(source);
  const ptr = alloc(bytes.length, 1);
  new Uint8Array(instance.exports.memory.buffer).set(bytes, ptr);
  let thrown = null;
  try {
    const ret = instance.exports[EVAL](ptr, bytes.length);
    const status = new DataView(instance.exports.memory.buffer).getInt32(ret + 4, true);
    if (status !== 0) thrown = `ruby exception status=${status}`;
  } catch (e) {
    thrown = `${e?.name ?? e}: ${e?.message ?? e}`;
  }
  return thrown;
}

function writeOutput(name) {
  fs.writeFileSync(`${DIR}/${name}.out`, stdoutChunks.join(""));
}

function dumpSnapshot(name) {
  for (const chunk of stdoutChunks) {
    const m = chunk.match(/^ruby=.*$/m);
    if (m) rubyLine = m[0];
  }
  const bytes = new Uint8Array(instance.exports.memory.buffer).slice();
  const meta = {
    wasm: WASM,
    wasmBytes: fs.statSync(WASM).size,
    wasmSha256: crypto.createHash("sha256").update(fs.readFileSync(WASM)).digest("hex"),
    ruby: rubyLine ?? "unknown",
    module: moduleInfo,
    memPages: bytes.length / 65536,
    memBytes: bytes.length,
    memSha256: crypto.createHash("sha256").update(bytes).digest("hex"),
    asyncifyState: instance.exports.asyncify_get_state(),
    // Facts established with wasm-tools on the module (see README):
    globals: "3 module-internal mutables: stack pointer, asyncify state, asyncify data; none exported",
    table: "1 static funcref table from a single element segment; no table.set/table.grow/elem.drop",
    hostState: "WASI fd table (stdout/stderr only) and the JS ABI registries (unused by this program)",
    note: "raw guest linear memory only; no Ruby object was serialised",
  };
  fs.writeFileSync(`${DIR}/${name}.mem`, bytes);
  fs.writeFileSync(`${DIR}/${name}.json`, JSON.stringify(meta, null, 2));
  process.stderr.write(
    `[host] ${name}: ${bytes.length} bytes sha256=${meta.memSha256} asyncify_state=${meta.asyncifyState}\n`,
  );
  return meta;
}

function restoreSnapshot(name) {
  const meta = JSON.parse(fs.readFileSync(`${DIR}/${name}.json`, "utf8"));
  if (meta.ruby && meta.ruby !== "unknown") rubyLine = meta.ruby;
  const snap = new Uint8Array(fs.readFileSync(`${DIR}/${name}.mem`));
  if (snap.length / 65536 !== meta.memPages) throw new Error("snapshot size mismatch");
  const wasmSha = crypto.createHash("sha256").update(fs.readFileSync(WASM)).digest("hex");
  if (wasmSha !== meta.wasmSha256) throw new Error("wasm binary does not match the snapshot");
  const mem = instance.exports.memory;
  const cur = mem.buffer.byteLength / 65536;
  if (meta.memPages > cur) mem.grow(meta.memPages - cur);
  new Uint8Array(mem.buffer).set(snap);
  process.stderr.write(`[host] ${name}: restored ${snap.length} bytes into a fresh instance\n`);
}

async function main() {
  switch (mode) {
    case "control": {
      await freshInstance({ initRuby: true });
      for (const stage of [1, 2, 3]) {
        const err = evalRuby(STAGE[stage]);
        if (err) throw new Error(`stage ${stage}: ${err}`);
      }
      writeOutput("control");
      break;
    }
    case "snapshot1": {
      await freshInstance({ initRuby: true });
      const err = evalRuby(STAGE[1]);
      if (err) throw new Error(`stage 1: ${err}`);
      writeOutput("stage1");
      dumpSnapshot("snapshot-1");
      break;
    }
    case "resume2": {
      await freshInstance({ initRuby: false });
      restoreSnapshot("snapshot-1");
      const err = evalRuby(STAGE[2]);
      if (err) throw new Error(`stage 2: ${err}`);
      writeOutput("stage2");
      dumpSnapshot("snapshot-2");
      break;
    }
    case "resume3": {
      await freshInstance({ initRuby: false });
      restoreSnapshot("snapshot-2");
      const err = evalRuby(STAGE[3]);
      if (err) throw new Error(`stage 3: ${err}`);
      writeOutput("stage3");
      break;
    }
    default:
      throw new Error(`unknown mode ${mode}`);
  }
}

main().then(
  () => process.exit(0),
  (e) => {
    console.error(e);
    process.exit(1);
  },
);
