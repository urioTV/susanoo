// The host half of the RGSS/wasm frame probe.
//
// One process is one "frontend": it boots the pinned CRuby/WASI reactor, steps
// the game once per frame through `rb-eval-string-protect`, reads the frame
// record the guest yields, validates its numeric ids against a host-owned
// resource manifest, encodes it into the binary description the wasm32 scene
// module reads, and keeps the module's item text.
//
// Modes (one process each):
//   control     steps 1..12 in one process, one live scene module (reference)
//   save        steps 1..4, then snapshot the guest's linear memory + the
//               host's scene state, resource table and ids            ("rgss-a")
//   resume      a fresh process: restore "rgss-a", GC, seed a *fresh* scene
//               module from the snapshot's scene state, steps 5..12
//   refusals    the three fail-closed checks: an unknown resource id, a
//               property id the module has to reject, a changed asset
//
// The only state that crosses a process boundary is raw guest linear memory,
// the host's resource table (id -> descriptor) and the host's scene state
// (id -> the properties already applied). No Ruby object is serialised and no
// Marshal is used.
import fs from "node:fs";
import crypto from "node:crypto";
import path from "node:path";
import { Sandbox, WASM, stepSource } from "./ruby_abi.mjs";
import {
  SceneModule,
  SceneRefused,
  encodeFrame,
  knownProp,
  patchProp,
  SEED,
} from "./scene_abi.mjs";

const SRC = process.env.RGSS_SRC ?? ".";
const FIXTURES = process.env.RGSS_FIXTURES ?? "/tmp/susanoo-wasm-state/rgss-fixtures";
const SCENE_WASM = process.env.RGSS_WASM ?? "";
const DIR = process.env.SPIKE_DIR ?? "/tmp/susanoo-wasm-state/out-rgss";
const mode = process.argv[2] ?? "control";

// The engine's own configuration, not guest data: the scene rectangle every
// sprite is laid out in, and the bitmap smoothing flags the engine installs.
const SCENE_GEOMETRY = [0.0, 0.0, 640.0, 480.0, 0.0, 0.0];
const SMOOTH = [0, 0];
const RGSS_VERSION = 3;
const TEXTURE_BASE = 100;
const LINES = 4;

// One host step per frame. `keys` is what the frontend sends into the fiber.
const SCHEDULE = [
  { step: 1, keys: [] },
  { step: 2, keys: ["C"] },
  { step: 3, keys: ["C"] },
  { step: 4, keys: ["C"] },
  { step: 5, keys: ["C"] }, // dialog open at its last line -> snapshot A
  { step: 6, keys: ["C"] },
  { step: 7, keys: ["B"] }, // bush depth on the hero
  { step: 8, keys: ["M"] }, // mirror the face
  { step: 9, keys: ["none"] },
  { step: 10, keys: ["C"] }, // dialog again
  { step: 11, keys: ["none"] },
  { step: 12, keys: ["none"] },
];
const SNAPSHOT_AFTER = 5;

class HostRefused extends Error {
  constructor(message) {
    super(message);
    this.name = "HostRefused";
  }
}

function fail(message) {
  throw new Error(message);
}

function assertEqual(what, got, want) {
  const a = JSON.stringify(got);
  const b = JSON.stringify(want);
  if (a !== b) fail(`${what}: got ${a}, want ${b}`);
}

function pad(n) {
  return String(n).padStart(2, "0");
}

// The host's resource manifest: built from the fixture directory at boot, and
// re-read from the snapshot's manifest on restore. Ids, texture ids and the
// declared bitmap size belong to the host; the guest only ever holds the id.
function scanFixtures(dir) {
  const out = [];
  const walk = (sub) => {
    for (const entry of fs.readdirSync(path.join(dir, sub), { withFileTypes: true })) {
      const rel = sub ? `${sub}/${entry.name}` : entry.name;
      if (entry.isDirectory()) {
        walk(rel);
        continue;
      }
      const bytes = fs.readFileSync(path.join(dir, rel));
      out.push({
        key: rel.replace(/\.[^./]+$/, ""),
        file: rel,
        kind: path.extname(rel).slice(1),
        bytes: bytes.length,
        sha256: crypto.createHash("sha256").update(bytes).digest("hex"),
      });
    }
  };
  walk("");
  out.sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
  // 64x48 is the descriptor the host declares for every placeholder fixture;
  // the real port would take it from the decoded bitmap.
  return out.map((res, i) => ({
    id: i + 1,
    ...res,
    texture: TEXTURE_BASE + i + 1,
    size: [64, 48],
    generation: 1,
  }));
}

// On restore the host must re-resolve every id it handed out. A resource whose
// bytes changed is a different resource: refuse instead of drawing something
// the snapshot never saw.
function reResolve(manifest) {
  const problems = [];
  for (const res of manifest) {
    const file = path.join(FIXTURES, res.file);
    if (!fs.existsSync(file)) {
      problems.push(`id ${res.id} (${res.key}): file missing`);
      continue;
    }
    const sha256 = crypto.createHash("sha256").update(fs.readFileSync(file)).digest("hex");
    if (sha256 !== res.sha256) {
      problems.push(`id ${res.id} (${res.key}): sha256 changed`);
    }
  }
  if (problems.length) {
    throw new HostRefused(`refusing to restore: ${problems.join("; ")}`);
  }
  for (const res of manifest) {
    process.stderr.write(
      `[host] resource id ${res.id} -> ${res.key} (${res.kind}, ${res.bytes} B, ` +
        `texture ${res.texture}, ${res.size.join("x")}, sha256=${res.sha256.slice(0, 12)}..., ` +
        `generation ${res.generation})\n`,
    );
  }
  return manifest;
}

// The host's copy of what the scene module retains: one entry per sprite id,
// the properties applied so far (in first-set order) and the resolved frame
// fields the last description carried. Written into the snapshot manifest so a
// fresh module can be seeded from it.
function emptyState(manifest, order = []) {
  return {
    byId: new Map(manifest.map((res) => [res.id, res])),
    order: [...order],
    props: new Map(), // id -> [[prop, value], ...] in first-set order
    resolved: new Map(), // id -> { texture, size, srcRect, color, tone, pattern }
  };
}

function mergeProps(state, id, deltas) {
  const applied = state.props.get(id) ?? [];
  const index = new Map(applied.map(([prop], i) => [prop, i]));
  for (const [prop, value] of deltas) {
    const at = index.get(prop);
    if (at === undefined) {
      index.set(prop, applied.length);
      applied.push([prop, value]);
    } else {
      applied[at] = [prop, value];
    }
  }
  state.props.set(id, applied);
  if (!state.order.includes(id)) state.order.push(id);
}

// One guest record -> the description the module reads. Every id is checked
// here first: an id the host never handed out is a refusal, not a guess.
function describeFrame(state, record) {
  if (!Array.isArray(record.sprites) || record.sprites.length === 0) {
    throw new HostRefused(`frame ${record.frame}: the record has no sprites`);
  }
  const sprites = record.sprites.map((sprite) => {
    const resource = state.byId.get(sprite.resource);
    if (!resource) {
      throw new HostRefused(
        `frame ${record.frame}: unknown resource id ${sprite.resource} ` +
          `(sprite ${sprite.id}); the host never handed that id out`,
      );
    }
    if (!Number.isInteger(sprite.id) || sprite.id < 1) {
      throw new HostRefused(`frame ${record.frame}: bad sprite id ${sprite.id}`);
    }
    for (const [prop] of sprite.props) {
      if (!knownProp(prop)) {
        throw new HostRefused(`frame ${record.frame}: unknown property id ${prop}`);
      }
    }
    const resolved = {
      texture: resource.texture,
      size: resource.size,
      srcRect: sprite.src_rect,
      color: sprite.color,
      tone: sprite.tone,
      pattern: !!sprite.pattern,
    };
    state.resolved.set(sprite.id, resolved);
    return { id: sprite.id, props: sprite.props, smooth: SMOOTH, ...resolved };
  });
  return { frame: record.frame, rgssVersion: RGSS_VERSION, geometry: SCENE_GEOMETRY, sprites };
}

// A seed description: every retained sprite with the properties already
// applied, in the order they were first set. `frame: 0` draws nothing.
function seedDescription(state) {
  const sprites = state.order.map((id) => {
    const resolved = state.resolved.get(id);
    if (!resolved) throw new HostRefused(`seed: no resolved frame for sprite ${id}`);
    return { id, props: state.props.get(id) ?? [], smooth: SMOOTH, ...resolved };
  });
  if (sprites.length === 0) throw new HostRefused("seed: the snapshot has no sprites");
  return {
    frame: SEED,
    rgssVersion: RGSS_VERSION,
    geometry: SCENE_GEOMETRY,
    sprites,
  };
}

// The dialog state machine, modelled here from the schedule alone: the guest's
// own report is compared against it, so a restore that lost the index shows up.
//
// The keys of step k are consumed by the update that runs *after* the fiber is
// resumed with them, i.e. before boundary k+1 — so the state at boundary k is
// the schedule's steps 2..k applied in order (step 1's keys began the guest and
// are gone with the fiber's first resume).
function dialogAt(step) {
  let open = false;
  let index = 0;
  for (let s = 2; s <= step; s++) {
    if (!SCHEDULE[s - 1].keys.includes("C")) continue;
    if (open) {
      index += 1;
      if (index >= LINES) {
        open = false;
        index = 0;
      }
    } else {
      open = true;
      index = 0;
    }
  }
  return { open, index };
}

function expectedHud(step) {
  const dialog = dialogAt(step);
  return {
    dialog_open: dialog.open,
    dialog_index: dialog.index,
    // One `update` runs per crossed boundary, starting from the hero's initial
    // (200, 160): the alias writes x, the primary name writes y, so the pair is
    // a function of the step alone and a restore that lost either shows up.
    hero_x: 200 + 4 * (step - 1),
    hero_y: 160 + 2 * (step - 1),
    window_opacity: Math.max(255 - 3 * (step - 1), 96),
    // A step's keys are consumed by the update before that step's boundary, so
    // their effect is visible at the boundary of the step that sent them.
    face_mirror: step >= 8 ? 1 : 0,
    hero_bush_depth: step >= 7 ? 12 : 0,
    alias_same: true,
    alias_id: 3,
    hero_id: 3,
  };
}

function checkRecord(step, record, state) {
  assertEqual(`frame ${step}: boundary number`, record.frame, step);
  assertEqual(
    `frame ${step}: keys delivered`,
    record.keys,
    SCHEDULE[step - 1].keys,
  );
  assertEqual(`frame ${step}: sprite count`, record.sprite_count, 3);
  assertEqual(
    `frame ${step}: sprite ids (paint order)`,
    record.sprites.map((s) => s.id),
    [1, 2, 3],
  );
  for (const [field, want] of Object.entries(expectedHud(step))) {
    assertEqual(`frame ${step}: ${field}`, record[field], want);
  }
  // The alias writes x through the other name every update; that mutation has
  // to arrive as an X delta on the *same* sprite id in every frame, including
  // the first one after the restore.
  const hero = record.sprites.find((s) => s.id === record.hero_id);
  if (!hero) fail(`frame ${step}: no sprite for the hero id ${record.hero_id}`);
  const movedX = step > 1 && hero.props.some(([prop]) => prop === 0);
  if (step > 1 && !movedX) {
    fail(`frame ${step}: the alias mutation did not arrive as an X delta on sprite ${hero.id}`);
  }
  assertEqual(
    `frame ${step}: retained scene records`,
    state.scene.spriteCount(),
    state.order.length,
  );
}

function susanooFrames(text) {
  const out = [];
  for (const line of text.split("\n")) {
    const m = line.match(/^SUSANOO_FRAME (\{.*\})$/);
    if (m) out.push(JSON.parse(m[1]));
  }
  return out;
}

function itemCount(text) {
  let n = 0;
  for (const line of text.split("\n")) {
    const m = line.match(/^frame \d+ sprite \d+ items=(\d+)$/);
    if (m) n += Number(m[1]);
  }
  return n;
}

async function bootGuest(sandbox, manifest) {
  const table = JSON.stringify(
    Object.fromEntries(manifest.map((res) => [res.key, res.id])),
  );
  sandbox.evalRuby(`SUSANOO_RESOURCE_TABLE = ${JSON.stringify(table)}`, {
    file: "(host prelude)",
  });
  sandbox.evalFile(path.join(SRC, "game", "engine_stub.rb"), "game/engine_stub.rb");
  sandbox.evalFile(path.join(SRC, "game", "scene_dialog.rb"), "game/scene_dialog.rb");
  sandbox.evalRuby("Susanoo.start(Scene_Dialog.new)", { file: "(host start)" });
}

// One host step: run the frame in the guest, validate its record, describe it
// with the scene module, and keep both the item text and the description (the
// native binary replays the descriptions, so wasm/native parity is checked on
// guest-produced data rather than on a fixed case list).
function stepOnce(state, step, keys, label) {
  const before = state.sandbox.stdout.length;
  state.sandbox.evalRuby(stepSource(keys), { file: "(host step)", line: step });
  const printed = state.sandbox.stdout.slice(before).join("");
  const records = susanooFrames(printed);
  if (records.length !== 1) {
    fail(`step ${step}: the guest yielded ${records.length} frame records, want 1`);
  }
  const record = records[0];
  if (record.frame !== step) {
    fail(`step ${step}: the guest is at frame ${record.frame}`);
  }
  checkRecord(step, record, state);
  const description = describeFrame(state, record);
  const bytes = encodeFrame(description);
  fs.writeFileSync(path.join(DIR, `desc-${label}-${pad(step)}.bin`), bytes);
  const text = state.scene.frame(bytes);
  for (const sprite of record.sprites) mergeProps(state, sprite.id, sprite.props);
  const retained = state.scene.spriteCount();
  if (retained !== state.order.length) {
    fail(
      `step ${step}: the scene module retains ${retained} records, the guest has ` +
        `${state.order.length} ids`,
    );
  }
  fs.appendFileSync(path.join(DIR, `quads-${label}.txt`), text);
  const items = itemCount(text);
  const dialog = record.dialog_open ? `open/${record.dialog_index}` : "closed";
  process.stdout.write(
    `FRAME ${pad(step)} keys=${JSON.stringify(keys).padEnd(13)} ` +
      `hero=(${record.hero_x},${record.hero_y}) dialog=${dialog.padEnd(9)} ` +
      `sprites=[${record.sprites.map((s) => s.id)}] ` +
      `deltas=[${record.sprites.map((s) => s.props.length)}] ` +
      `items=${items} op=${record.window_opacity}\n`,
  );
  return { record, description, text, items };
}

function sceneStateOf(state) {
  return {
    order: state.order,
    sprites: Object.fromEntries(
      state.order.map((id) => [
        id,
        {
          props: state.props.get(id) ?? [],
          resolved: state.resolved.get(id),
        },
      ]),
    ),
  };
}

function stateFromManifest(manifest, sceneState) {
  const state = emptyState(manifest, sceneState.order);
  for (const id of sceneState.order) {
    const entry = sceneState.sprites[id];
    state.props.set(id, entry.props);
    state.resolved.set(id, entry.resolved);
  }
  return state;
}

async function main() {
  fs.mkdirSync(DIR, { recursive: true });
  const manifest = scanFixtures(FIXTURES);
  process.stderr.write(
    `[host] ${manifest.length} fixtures, ${manifest.length} resource ids, ` +
      `scene module ${SCENE_WASM} (wasm=${WASM})\n`,
  );

  if (mode === "refusals") {
    await refusals(manifest);
    return;
  }
  if (mode === "control") {
    const scene = await SceneModule.load(SCENE_WASM);
    const sandbox = new Sandbox();
    await sandbox.boot();
    const state = { ...emptyState(manifest), scene, sandbox };
    bootGuest(sandbox, manifest);
    for (const { step, keys } of SCHEDULE) stepOnce(state, step, keys, "control");
    await summary(sandbox);
    sandbox.writeOutput("control");
    return;
  }
  if (mode === "save") {
    const scene = await SceneModule.load(SCENE_WASM);
    const sandbox = new Sandbox();
    await sandbox.boot();
    const state = { ...emptyState(manifest), scene, sandbox };
    bootGuest(sandbox, manifest);
    for (const { step, keys } of SCHEDULE.slice(0, SNAPSHOT_AFTER)) {
      stepOnce(state, step, keys, "save");
    }
    sandbox.writeOutput("stage1");
    sandbox.snapshot("rgss-a", {
      step: SNAPSHOT_AFTER,
      suspend:
        "frame fiber suspended at its frame-5 yield, dialog open at its last line",
      resources: manifest,
      sceneState: sceneStateOf(state),
      retainedSceneRecords: scene.spriteCount(),
      spriteIds: state.order,
      alias: { aliasId: 3, heroId: 3 },
      sceneModule: SCENE_WASM,
    });
    return;
  }
  if (mode === "resume") {
    // A fresh process: fresh guest instance, fresh scene module. The only
    // things carried over are the memory image and the host's own bookkeeping.
    const meta = JSON.parse(fs.readFileSync(path.join(DIR, "rgss-a.json"), "utf8"));
    reResolve(meta.resources);
    const scene = await SceneModule.load(SCENE_WASM);
    const sandbox = new Sandbox();
    await sandbox.boot({ initRuby: false });
    sandbox.restore("rgss-a");
    // A full GC has to scan the suspended fiber's saved stack, which now lives
    // in restored memory.
    sandbox.evalRuby("GC.start", { file: "(host gc)" });
    const state = { ...stateFromManifest(meta.resources, meta.sceneState), scene, sandbox };
    const seed = encodeFrame(seedDescription(state));
    fs.writeFileSync(path.join(DIR, "desc-resume-seed.bin"), seed);
    const seeded = scene.frame(seed);
    if (seeded !== "") fail(`the seed described ${seeded.length} bytes of items`);
    assertEqual(
      "restore: seeded scene records",
      scene.spriteCount(),
      meta.sceneState.order.length,
    );
    assertEqual(
      "restore: sprite ids held by the guest",
      meta.spriteIds,
      state.order,
    );
    process.stderr.write(
      `[host] seeded ${scene.spriteCount()} scene records from the snapshot ` +
        `(${state.order.length} ids), then stepping ${SCHEDULE.length - SNAPSHOT_AFTER} frames\n`,
    );
    for (const { step, keys } of SCHEDULE.slice(SNAPSHOT_AFTER)) {
      stepOnce(state, step, keys, "resume");
    }
    await summary(sandbox);
    sandbox.writeOutput("stage2");
    return;
  }
  fail(`unknown mode ${mode}`);
}

async function summary(sandbox) {
  sandbox.evalRuby('puts "SUMMARY " + Susanoo.summary', { file: "(host summary)" });
  const line = sandbox.stdout.join("\n").split("\n").filter((l) => l.startsWith("SUMMARY "));
  process.stderr.write(`[host] ${line[line.length - 1] ?? "SUMMARY {}"}\n`);
}

// The three fail-closed checks. None of them needs a guest: they are the
// boundaries a bad id or a changed asset runs into.
async function refusals(manifest) {
  const scene = await SceneModule.load(SCENE_WASM);
  const state = emptyState(manifest);
  const outcome = (label, fn) => {
    try {
      fn();
      fail(`${label}: was accepted`);
    } catch (error) {
      if (!(error instanceof HostRefused) && !(error instanceof SceneRefused)) throw error;
      const name = error instanceof SceneRefused ? "scene module" : "host";
      const line = `HOST-REFUSED ${label}: ${name} refused: ${error.message}\n`;
      process.stdout.write(line);
      fs.appendFileSync(path.join(DIR, "refusals.out"), line);
    }
  };

  // 1. A resource id the host never handed out.
  outcome("unknown resource id", () => {
    const record = {
      frame: 1,
      sprites: [
        {
          id: 1,
          props: [[0, 16.0]],
          resource: 999,
          src_rect: [0, 0, 64, 48],
          color: [0, 0, 0, 0],
          tone: [0, 0, 0, 0],
          pattern: false,
        },
      ],
    };
    describeFrame(state, record);
  });

  // 2. A property id the scene record does not know: the checked encoder
  //    writes the frame, the patch makes the buffer invalid, the module refuses.
  outcome("unknown property id", () => {
    const record = {
      frame: 1,
      sprites: [
        {
          id: 1,
          props: [[0, 16.0]],
          resource: manifest[0].id,
          src_rect: [0, 0, 64, 48],
          color: [0, 0, 0, 0],
          tone: [0, 0, 0, 0],
          pattern: false,
        },
      ],
    };
    const bytes = encodeFrame(describeFrame(emptyState(manifest), record));
    scene.frame(patchProp(bytes, 0, 0, 999));
  });

  // 3. A snapshot whose asset changed on disk.
  const metaPath = path.join(DIR, "rgss-a.json");
  if (fs.existsSync(metaPath)) {
    const meta = JSON.parse(fs.readFileSync(metaPath, "utf8"));
    outcome("changed asset", () => {
      const victim = meta.resources[0];
      const file = path.join(FIXTURES, victim.file);
      const original = fs.readFileSync(file);
      fs.writeFileSync(file, Buffer.concat([original, Buffer.from("# tampered\n")]));
      try {
        reResolve(meta.resources);
      } finally {
        fs.writeFileSync(file, original);
      }
    });
  } else {
    process.stderr.write("[host] refusals: no snapshot on disk, changed-asset check skipped\n");
  }
  fs.writeFileSync(path.join(DIR, "refusals.done"), "ok\n");
}

main().then(
  () => process.exit(0),
  (e) => {
    console.error(e);
    process.exit(1);
  },
);
