// The host side of the scene module: encode one frame description into the
// wasm32 module's linear memory, run it, and read the item text back.
//
// Every offset is checked in both directions — the host checks the range it is
// about to write against `memory.byteLength` and the range the guest reports
// against the same buffer, and the module itself checks the pointer/length it
// is handed (`scene_frame` in ../src/lib.rs). A refusal is a status word and a
// thrown `SceneRefused`, never an empty picture.
import fs from "node:fs";

export const MAGIC = 0x4d524653; // "SFRM" little-endian
export const TRAILER = 0x444e4553; // "SEND" little-endian
export const VERSION = 1;
export const HEADER_BYTES = 68;
export const SPRITE_RECORD_BYTES = 136;
export const MAX_DESC_BYTES = 64 * 1024;
export const MAX_SPRITES = 64;
export const MAX_PROPS = 96;
export const MAX_SPRITE_ID = 4096;
export const MAX_BITMAP_SIDE = 8192;
/// `frame` value meaning "seed the retained scene state, describe nothing".
export const SEED = 0;

/// The property ids the scene record accepts for a sprite: `sprite::Prop`
/// (0..=23) and the six shared geometry values (100..=105). Anything else is
/// refused by the module; the host refuses it first so a bad id never reaches
/// the guest.
export function knownProp(id) {
  return (Number.isInteger(id) && id >= 0 && id <= 23) || (id >= 100 && id <= 105);
}

export class SceneRefused extends Error {
  constructor(message, status) {
    super(message);
    this.name = "SceneRefused";
    this.status = status;
  }
}

/// Write the description layout of ../src/desc.rs. Everything is validated
/// here as well as in the module: an id outside its range, an unknown property
/// id, a bad flag or a description that would not fit the limit throws instead
/// of being sent.
export function encodeFrame({ frame, rgssVersion = 3, geometry, sprites }) {
  if (!Number.isInteger(frame) || frame < 0 || frame > 0xffffffff) {
    throw new Error(`bad frame ${frame}`);
  }
  if (!(rgssVersion >= 1 && rgssVersion <= 3)) {
    throw new Error(`bad rgss_version ${rgssVersion}`);
  }
  if (!Array.isArray(geometry) || geometry.length !== 6) {
    throw new Error("geometry must be 6 numbers");
  }
  if (!Array.isArray(sprites) || sprites.length < 1 || sprites.length > MAX_SPRITES) {
    throw new Error(`bad sprite count ${sprites?.length}`);
  }
  const size =
    HEADER_BYTES +
    sprites.reduce(
      (sum, sprite) => sum + SPRITE_RECORD_BYTES + 12 * sprite.props.length,
      0,
    ) +
    4;
  if (size > MAX_DESC_BYTES) {
    throw new Error(`description would be ${size} bytes, limit ${MAX_DESC_BYTES}`);
  }

  const buf = Buffer.alloc(size);
  let at = 0;
  const u32 = (v) => {
    buf.writeUInt32LE(v >>> 0, at);
    at += 4;
  };
  const i32 = (v) => {
    buf.writeInt32LE(v | 0, at);
    at += 4;
  };
  const f64 = (v) => {
    buf.writeDoubleLE(v, at);
    at += 8;
  };
  const f32 = (v) => {
    buf.writeFloatLE(v, at);
    at += 4;
  };
  const flag = (v, what) => {
    if (v !== 0 && v !== 1) throw new Error(`${what} is ${v}, want 0 or 1`);
    u32(v);
  };

  u32(MAGIC);
  u32(VERSION);
  u32(frame);
  u32(rgssVersion);
  u32(sprites.length);
  for (const v of geometry) f64(v);

  const seen = new Set();
  for (const sprite of sprites) {
    if (!Number.isInteger(sprite.id) || sprite.id < 1 || sprite.id > MAX_SPRITE_ID) {
      throw new Error(`bad sprite id ${sprite.id}`);
    }
    if (seen.has(sprite.id)) throw new Error(`duplicate sprite id ${sprite.id}`);
    seen.add(sprite.id);
    if (!Array.isArray(sprite.props) || sprite.props.length > MAX_PROPS) {
      throw new Error(`bad property count for sprite ${sprite.id}`);
    }
    i32(sprite.id);
    u32(sprite.props.length);
    for (const [prop, value] of sprite.props) {
      if (!knownProp(prop)) throw new Error(`unknown property id ${prop}`);
      if (typeof value !== "number" || !Number.isFinite(value)) {
        throw new Error(`property ${prop} of sprite ${sprite.id} is not a number`);
      }
      i32(prop);
      f64(value);
    }
    const [w, h] = sprite.size ?? [];
    if (!(Number.isInteger(w) && w >= 1 && w <= MAX_BITMAP_SIDE)) {
      throw new Error(`bad bitmap width ${w} for sprite ${sprite.id}`);
    }
    if (!(Number.isInteger(h) && h >= 1 && h <= MAX_BITMAP_SIDE)) {
      throw new Error(`bad bitmap height ${h} for sprite ${sprite.id}`);
    }
    if (!Number.isInteger(sprite.texture) || sprite.texture < 1) {
      throw new Error(`bad texture id ${sprite.texture} for sprite ${sprite.id}`);
    }
    i32(sprite.texture);
    i32(w);
    i32(h);
    for (const v of sprite.srcRect ?? [0, 0, 0, 0]) i32(v | 0);
    for (const v of sprite.color ?? [0, 0, 0, 0]) f64(v);
    for (const v of sprite.tone ?? [0, 0, 0, 0]) f64(v);
    flag(sprite.pattern ? 1 : 0, "pattern");
    for (const v of sprite.smooth ?? [0, 0]) i32(v | 0);
    const flash = sprite.flash ?? {};
    flag(flash.on ? 1 : 0, "flash");
    for (const v of flash.color ?? [0, 0, 0, 0]) f32(v);
    flag(flash.hides ? 1 : 0, "flash_hides");
  }
  u32(TRAILER);

  if (at !== size) throw new Error(`encoder wrote ${at} of ${size} bytes`);
  return buf;
}

/// Rewrite the `index`-th property id of the `spriteIndex`-th sprite. Only the
/// refusal test uses it: it makes the host send a buffer the *module* has to
/// reject, with the checked encoder still producing the rest.
export function patchProp(bytes, spriteIndex, propIndex, propId) {
  let at = HEADER_BYTES;
  for (let i = 0; i < spriteIndex; i++) {
    const props = bytes.readUInt32LE(at + 4);
    at += SPRITE_RECORD_BYTES + 12 * props;
  }
  const props = bytes.readUInt32LE(at + 4);
  if (propIndex >= props) throw new Error(`sprite ${spriteIndex} has ${props} props`);
  bytes.writeInt32LE(propId | 0, at + 8 + 12 * propIndex);
  return bytes;
}

/// One instantiated module. `scene.frame()` is one frame; the module keeps one
/// scene record per sprite id, so a description only has to carry the deltas.
export class SceneModule {
  constructor(instance, info) {
    this.instance = instance;
    this.exports = instance.exports;
    this.info = info;
  }

  static async load(path) {
    const bytes = fs.readFileSync(path);
    const module = await WebAssembly.compile(bytes);
    const imports = WebAssembly.Module.imports(module);
    if (imports.length !== 0) {
      throw new Error(`the scene module must be import-free, got ${JSON.stringify(imports)}`);
    }
    const instance = await WebAssembly.instantiate(module, {});
    for (const name of [
      "memory",
      "scene_alloc",
      "scene_frame",
      "scene_out_ptr",
      "scene_out_len",
      "scene_sprite_count",
    ]) {
      if (!(name in instance.exports)) throw new Error(`missing export ${name}`);
    }
    return new SceneModule(instance, {
      wasm: path,
      exports: WebAssembly.Module.exports(module).map((e) => e.name),
    });
  }

  /// Whether `ptr..ptr+len` is inside this module's memory right now.
  checkRange(ptr, len, what, { allowEmpty = false } = {}) {
    const bytes = this.exports.memory.buffer.byteLength;
    if (!Number.isInteger(ptr) || ptr < 0) throw new Error(`${what}: bad offset ${ptr}`);
    if (!Number.isInteger(len) || len < 0) throw new Error(`${what}: bad length ${len}`);
    if (!allowEmpty && len === 0) throw new Error(`${what}: empty range`);
    if (ptr > bytes || len > bytes - ptr) {
      throw new Error(`${what}: ${ptr}+${len} is outside ${bytes} bytes of linear memory`);
    }
  }

  /// Run one description. Returns the item text; throws `SceneRefused` when the
  /// module refuses the description (the frame draws nothing).
  frame(bytes) {
    if (!Buffer.isBuffer(bytes) || bytes.length === 0 || bytes.length > MAX_DESC_BYTES) {
      throw new Error(`bad description of ${bytes?.length} bytes`);
    }
    const ptr = this.exports.scene_alloc(bytes.length);
    this.checkRange(ptr, bytes.length, "description (allocated)");
    new Uint8Array(this.exports.memory.buffer, ptr, bytes.length).set(bytes);
    const status = this.exports.scene_frame(ptr, bytes.length);
    const outPtr = this.exports.scene_out_ptr();
    const outLen = this.exports.scene_out_len();
    this.checkRange(outPtr, outLen, "item text", { allowEmpty: true });
    const text = Buffer.from(this.exports.memory.buffer, outPtr, outLen).toString("utf8");
    if (status !== 0) {
      throw new SceneRefused(text.trim() || `status ${status}`, status);
    }
    return text;
  }

  /// How many scene records this instance retains.
  spriteCount() {
    return this.exports.scene_sprite_count();
  }
}
