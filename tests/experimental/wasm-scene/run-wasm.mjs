// Loads the wasm32 build of the probe and prints its oracle text to stdout.
// Usage: node run-wasm.mjs <path-to-susanoo_wasm_scene_probe.wasm>
import { readFileSync } from "node:fs";

const bytes = readFileSync(process.argv[2]);
const module = await WebAssembly.compile(bytes);
const imports = WebAssembly.Module.imports(module);
if (imports.length !== 0) {
  console.error(`unexpected imports: ${JSON.stringify(imports)}`);
  process.exit(2);
}
const { exports } = await WebAssembly.instantiate(module, {});
const len = exports.probe_run();
const ptr = exports.probe_ptr();
const text = Buffer.from(exports.memory.buffer, ptr, len).toString("utf8");
process.stdout.write(text);
