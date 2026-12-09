// Nested-fiber probe: does an "automatic render yield" made inside a second
// Ruby fiber reach the host?
//
// The scene runs the ordinary RGSS loop on the fiber the host owns, and a
// cutscene on a second fiber the guest resumes itself (Scene_Map#update). Both
// call Graphics.update, which is Fiber.yield. A Fiber.yield returns to whichever
// fiber resumed the current one, so only the outer fiber's yields come back to
// the host's step eval.
//
// Modes: control (6 steps in one process), save (steps 1..2 + snapshot),
// restore (restore, steps 3..6). `save`+`restore` must reproduce the control,
// including the second fiber, which is suspended in the snapshot on its own.
import fs from "node:fs";
import path from "node:path";
import { Sandbox, DIR, framesOf, stepSource } from "./ruby_abi.mjs";

const SRC = process.env.SPIKE_SRC ?? "/tmp/susanoo-wasm-state/src";
const FIXTURES = process.env.SPIKE_FIXTURES ?? "/tmp/susanoo-wasm-state/fixtures";
const mode = process.argv[2] ?? "control";

const STEPS = 6;
// The frame the host owns at the end of each step. Frames 2, 4, 6, 8 are made
// inside the nested fiber and never become a boundary the host sees.
const HOST_VIEWS = [1, 3, 5, 7, 9, 10];
const NESTED_FRAMES = [2, 4, 6, 8];

const trace = [];
const sandbox = new Sandbox();
sandbox.onStdout = (s) => trace.push(s);

// Console-only report: it must not enter the compared trace.
function report(line) {
  process.stderr.write(`${line}\n`);
  process.stdout.write(`${line}\n`);
}

function fail(msg) {
  throw new Error(msg);
}

function assertEqual(what, got, want) {
  const a = JSON.stringify(got);
  const b = JSON.stringify(want);
  if (a !== b) fail(`${what}: got ${a}, want ${b}`);
}

// Host-assigned resource ids, same deterministic rule as frame_yield.mjs.
function resourcesTable(dir) {
  const table = {};
  let id = 0;
  for (const rel of walk(dir, "").sort()) table[rel.replace(/\.[^./]+$/, "")] = ++id;
  return table;
}

function walk(dir, sub) {
  const out = [];
  for (const entry of fs.readdirSync(path.join(dir, sub), { withFileTypes: true })) {
    const rel = sub ? `${sub}/${entry.name}` : entry.name;
    if (entry.isDirectory()) out.push(...walk(dir, rel));
    else out.push(rel);
  }
  return out;
}

async function bootGame() {
  sandbox.manifest = resourcesTable(FIXTURES);
  sandbox.evalRuby(
    `SUSANOO_RESOURCE_TABLE = ${JSON.stringify(JSON.stringify(sandbox.manifest))}`,
    { file: "(host prelude)" },
  );
  sandbox.evalFile(path.join(SRC, "game", "engine_stub.rb"), "game/engine_stub.rb");
  sandbox.evalFile(path.join(SRC, "game", "rgss_cutscene.rb"), "game/rgss_cutscene.rb");
}

// One host step, then the host asks the engine which frame it now owns. The
// second eval is the stand-in for "the frontend asks the engine what to present".
function step(keys, n) {
  sandbox.evalRuby(stepSource(keys), { file: "(host step)", line: n });
  sandbox.evalRuby(
    `puts "HOST-VIEW step=#{${n}} frame=#{Graphics.frame} ` +
      `nested=#{($nested_fiber&.alive?).inspect}"`,
    { file: "(host query)", line: n },
  );
}

function analyse(text) {
  const records = framesOf(text);
  const views = [
    ...text.matchAll(/^HOST-VIEW step=(\d+) frame=(\d+) nested=(\w+)$/gm),
  ].map((m) => ({ step: Number(m[1]), frame: Number(m[2]), nested: m[3] === "true" }));
  return {
    records,
    views,
    outer: records.filter((r) => r.fiber === "outer"),
    nested: records.filter((r) => r.fiber === "nested"),
  };
}

function summaryOf(text) {
  const line = text.split("\n").find((l) => l.startsWith("SUMMARY "));
  if (!line) fail("no SUMMARY line");
  return JSON.parse(line.slice("SUMMARY ".length));
}

async function main() {
  fs.mkdirSync(DIR, { recursive: true });
  const restoring = mode === "restore";
  if (!["control", "save", "restore"].includes(mode)) fail(`unknown mode ${mode}`);

  await sandbox.boot({ initRuby: !restoring });
  if (restoring) {
    sandbox.restore("nested-a");
    // Both fibers are suspended in the snapshot; a full GC has to scan both
    // saved stacks before the next step.
    sandbox.evalRuby("GC.start", { file: "(host gc)" });
    for (let n = 3; n <= STEPS; n++) step(["none"], n);
  } else {
    await bootGame();
    for (let n = 1; n <= (mode === "save" ? 2 : STEPS); n++) step(["none"], n);
  }

  const text = trace.join("");
  const got = analyse(text);
  const after = restoring ? "restore" : mode;

  // Host boundaries: exactly the outer fiber's yields, in order.
  // The snapshot is taken at the boundary the last save step already reported,
  // so the first step after a restore advances past it.
  const expectViews = restoring
    ? HOST_VIEWS.slice(2)
    : mode === "save"
      ? HOST_VIEWS.slice(0, 2)
      : HOST_VIEWS;
  const expectNested = restoring
    ? NESTED_FRAMES.slice(1)
    : mode === "save"
      ? NESTED_FRAMES.slice(0, 1)
      : NESTED_FRAMES;
  assertEqual(
    `${after}: host views`,
    got.views.map((v) => v.frame),
    expectViews,
  );
  assertEqual(
    `${after}: host boundary frames`,
    got.outer.map((r) => r.frame),
    expectViews,
  );
  // Frames the guest made inside the cutscene fiber.
  assertEqual(
    `${after}: nested-fiber frames`,
    got.nested.map((r) => r.frame),
    expectNested,
  );

  if (mode === "save") {
    sandbox.writeOutput("nested-stage1", text);
    sandbox.snapshot("nested-a", {
      step: 2,
      suspend:
        "frame fiber suspended at its frame-3 yield; cutscene fiber suspended at its frame-2 yield",
      resources: sandbox.manifest,
    });
    return;
  }

  sandbox.evalRuby('puts "SUMMARY " + Susanoo.summary', { file: "(host query)" });
  const state = summaryOf(trace.join(""));
  assertEqual(`${after}: guest frames`, state.frames, 10);
  assertEqual(`${after}: cutscene rounds`, state.hud.cutscene_index, 4);
  assertEqual(`${after}: cutscene log`, state.hud.cutscene_log, [
    "round1",
    "resumed1",
    "round2",
    "resumed2",
    "round3",
    "resumed3",
    "round4",
    "resumed4",
    "done",
  ]);

  if (mode === "control") {
    sandbox.writeOutput("nested-control", trace.join(""));
    return;
  }

  sandbox.writeOutput("nested-stage2", trace.join(""));
  const final = analyse(trace.join(""));
  report(
    `NESTED-FIBER after the restore: host_visible_frames=${final.outer.length} ` +
      `nested_fiber_frames=${final.nested.length}`,
  );
  report(
    "NESTED-FIBER only the outer fiber's yields returned from rb-eval-string-protect; " +
      "the cutscene's yields returned to the guest that resumed it",
  );
  report(
    "NESTED-FIBER (its frames rode inside the host step's continuation and were " +
      "coalesced with the next outer frame)",
  );
}

main().then(
  () => process.exit(0),
  (e) => {
    console.error(e);
    process.exit(1);
  },
);
