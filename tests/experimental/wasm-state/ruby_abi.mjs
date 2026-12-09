// Minimal host ABI shared by the frame-yield probes.
//
// It boots the pinned upstream CRuby 3.4 WASI reactor (npm @ruby/3.4-wasm-wasi),
// calls the same canonical-ABI export the JS binding uses
// (`rb-eval-string-protect`), and snapshots/restores guest linear memory the way
// `ruby_state.mjs` does. Nothing here is Susanoo code: this is a host stand-in
// for the frontend that would step an RGSS frame per `rb-eval-string-protect`
// call.
import fs from "node:fs";
import crypto from "node:crypto";
import { WASI, File, OpenFile, ConsoleStdout } from "@bjorn3/browser_wasi_shim";
import { RubyVM } from "@ruby/wasm-wasi/dist/vm";

export const EVAL =
  "rb-eval-string-protect: func(str: string) -> tuple<handle<rb-abi-value>, s32>";
export const WASM =
  process.env.RUBY_WASM ?? "/tmp/susanoo-wasm-state/ruby+stdlib.wasm";
export const DIR = process.env.SPIKE_DIR ?? "/tmp/susanoo-wasm-state/out";

const enc = new TextEncoder();
const dec = new TextDecoder();

// One guest instance plus its stdout capture. Every Ruby-level error is turned
// into a thrown Error with the guest's own message, so a failing probe says why.
export class Sandbox {
  constructor({ wasm = WASM, tag = "guest" } = {}) {
    this.wasm = wasm;
    this.tag = tag;
    this.stdout = [];
    this.stderr = [];
    this.onStdout = null;
    this.instance = null;
    this.moduleInfo = null;
  }

  async boot({ initRuby = true } = {}) {
    const bytes = fs.readFileSync(this.wasm);
    const module = await WebAssembly.compile(bytes);
    this.moduleInfo = {
      imports: WebAssembly.Module.imports(module).length,
      exports: WebAssembly.Module.exports(module).length,
    };
    this.wasmSha256 = crypto.createHash("sha256").update(bytes).digest("hex");
    const fds = [
      new OpenFile(new File([])),
      new ConsoleStdout((d) => {
        const s = dec.decode(d);
        this.stdout.push(s);
        this.onStdout?.(s);
        process.stdout.write(s);
      }),
      new ConsoleStdout((d) => {
        const s = dec.decode(d);
        this.stderr.push(s);
        process.stderr.write(s);
      }),
    ];
    const wasi = new WASI([], [], fds, { debug: false });
    const vm = new RubyVM();
    const imports = { wasi_snapshot_preview1: wasi.wasiImport };
    vm.addToImports(imports);
    const instance = await WebAssembly.instantiate(module, imports);
    this.instance = instance;
    this.vm = vm;
    await vm.setInstance(instance);
    // Reactors run their constructor here. A restore happens *after* this, so
    // the restored image is what counts.
    wasi.initialize(instance);
    if (initRuby) vm.initialize(["ruby.wasm", "-EUTF-8", "-e_=0"]);
    return this;
  }

  alloc(len, align = 1) {
    const p = this.instance.exports.cabi_realloc(0, 0, align, len);
    if (!p) throw new Error("cabi_realloc returned 0");
    return p;
  }

  // Raw canonical-ABI eval. Returns { status, trapped } instead of throwing: a
  // Ruby exception is reported through the status word, a wasm trap through a
  // JS exception.
  evalRaw(source) {
    const bytes = enc.encode(source);
    const ptr = this.alloc(bytes.length, 1);
    new Uint8Array(this.instance.exports.memory.buffer).set(bytes, ptr);
    try {
      const ret = this.instance.exports[EVAL](ptr, bytes.length);
      const status = new DataView(
        this.instance.exports.memory.buffer,
      ).getInt32(ret + 4, true);
      return { status, trapped: null };
    } catch (e) {
      return { status: null, trapped: `${e?.name ?? e}: ${e?.message ?? e}` };
    }
  }

  // Eval with diagnostics: any Ruby exception is printed with its backtrace by
  // the guest (which also keeps the exception alive) and then thrown here.
  //
  // The source travels base64-encoded: embedded in a Ruby double-quoted literal
  // the game's own "#{...}" would interpolate in the wrapper's context instead
  // of being parsed by the inner eval.
  evalRuby(source, { file = "(host)", line = 1 } = {}) {
    const b64 = Buffer.from(source, "utf8").toString("base64");
    const wrapped = [
      "begin",
      `  TOPLEVEL_BINDING.eval(${JSON.stringify(b64)}.unpack1("m0"), ${JSON.stringify(file)}, ${line})`,
      "rescue Exception => e",
      '  puts "RUBY-ERROR: #{e.class}: #{e.message}"',
      '  puts e.backtrace.first(12).map { |l| "  at #{l}" }.join("\\n")',
      "  raise",
      "end",
    ].join("\n");
    const { status, trapped } = this.evalRaw(wrapped);
    if (trapped) throw new Error(`guest trap in ${file}: ${trapped}`);
    if (status !== 0) {
      throw new Error(`guest raised in ${file} (status=${status}); see stdout`);
    }
  }

  // `label` is the file name the guest reports in backtraces: a repo-relative
  // path, so a trace says "game/rgss_game.rb:96" and never a checkout path.
  evalFile(path, label = path) {
    this.evalRuby(fs.readFileSync(path, "utf8"), { file: label, line: 1 });
  }

  memoryBytes() {
    return new Uint8Array(this.instance.exports.memory.buffer).slice();
  }

  // Snapshot = raw guest linear memory + a host-side manifest. No Ruby object is
  // serialised and no Marshal is used.
  snapshot(name, manifest = {}) {
    const bytes = this.memoryBytes();
    const memSha256 = crypto.createHash("sha256").update(bytes).digest("hex");
    const meta = {
      name,
      formatVersion: 1,
      wasm: this.wasm,
      wasmSha256: this.wasmSha256,
      module: this.moduleInfo,
      memPages: bytes.length / 65536,
      memBytes: bytes.length,
      memSha256,
      asyncifyState: this.instance.exports.asyncify_get_state?.() ?? "n/a",
      globals:
        "3 module-internal mutables (stack pointer, asyncify state/data); none exported",
      ...manifest,
    };
    fs.writeFileSync(`${DIR}/${name}.mem`, bytes);
    fs.writeFileSync(`${DIR}/${name}.json`, JSON.stringify(meta, null, 2));
    process.stderr.write(
      `[host] snapshot ${name}: ${bytes.length} bytes sha256=${memSha256}\n`,
    );
    return meta;
  }

  // Restore into this (already booted, Ruby not initialised) instance.
  restore(name) {
    const meta = JSON.parse(fs.readFileSync(`${DIR}/${name}.json`, "utf8"));
    if (meta.wasmSha256 !== this.wasmSha256) {
      throw new Error(`${name}: wasm binary does not match the snapshot`);
    }
    const snap = new Uint8Array(fs.readFileSync(`${DIR}/${name}.mem`));
    if (snap.length !== meta.memBytes) {
      throw new Error(`${name}: snapshot size mismatch`);
    }
    const mem = this.instance.exports.memory;
    const cur = mem.buffer.byteLength / 65536;
    if (meta.memPages > cur) mem.grow(meta.memPages - cur);
    new Uint8Array(mem.buffer).set(snap);
    process.stderr.write(
      `[host] restore ${name}: ${snap.length} bytes into a fresh instance\n`,
    );
    return meta;
  }

  writeOutput(name, text = this.stdout.join("")) {
    fs.writeFileSync(`${DIR}/${name}.out`, text);
  }
}

// The per-frame host step. This is the whole "frontend" of the probe: one fresh
// program per frame, handed to rb-eval-string-protect. The guest program never
// sees this source; it is the engine's own call.
export function stepSource(keys) {
  const ruby = keys.map((k) => `:${k}`).join(", ");
  return `Susanoo.step([${ruby}])`;
}

// Parse the guest's per-frame lines ("FRAME <json>") into objects.
export function framesOf(text) {
  const out = [];
  for (const line of text.split("\n")) {
    const m = line.match(/^FRAME (\{.*\})$/);
    if (m) out.push(JSON.parse(m[1]));
  }
  return out;
}
