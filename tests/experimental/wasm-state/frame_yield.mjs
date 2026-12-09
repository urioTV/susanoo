// Frame-by-frame probe: an RGSS-shaped game whose Graphics.update is a
// guest-side Fiber.yield, stepped once per frame by the host through
// rb-eval-string-protect, snapshotted at a dialog frame and at a battle frame,
// restored in fresh processes, and compared with a one-process control.
//
// Modes (one process each):
//   control        steps 1..12 in one process (the reference)
//   save1          steps 1..5, then snapshot "frames-a"
//   resume2        restore "frames-a", steps 6..8, then snapshot "frames-b"
//   resume3        restore "frames-b", steps 9..12
//   restore-stale  a fresh process refuses to restore because a resource the
//                  host manifest pins changed on disk
//
// The only state exported between processes is raw guest linear memory plus the
// host's resource manifest. No Ruby object is serialised and no Marshal is used.
import fs from "node:fs";
import crypto from "node:crypto";
import path from "node:path";
import {
  Sandbox,
  DIR,
  WASM,
  framesOf,
  stepSource,
} from "./ruby_abi.mjs";

const SRC = process.env.SPIKE_SRC ?? "/tmp/susanoo-wasm-state/src";
const FIXTURES = process.env.SPIKE_FIXTURES ?? "/tmp/susanoo-wasm-state/fixtures";
const mode = process.argv[2] ?? "control";

// One host step per frame. `keys` is what the frontend sends into the fiber.
const SCHEDULE = [
  { step: 1, keys: [] },
  { step: 2, keys: ["none"] },
  { step: 3, keys: ["C"] },
  { step: 4, keys: ["C"] },
  { step: 5, keys: ["C"] }, // dialog open, one line left -> snapshot A
  { step: 6, keys: ["C"] }, // dialog closes
  { step: 7, keys: ["B"] }, // battle round 1
  { step: 8, keys: ["none"] }, // battle round 2 -> snapshot B
  { step: 9, keys: ["ABORT"] }, // rescue + ensure of a pre-snapshot region
  { step: 10, keys: ["none"] },
  { step: 11, keys: ["C"] }, // dialog again
  { step: 12, keys: ["C"] },
];

// State the game must show at each boundary, on top of the key check. Every
// entry is a full field comparison: a restored run must be indistinguishable
// from the one-process control.
const EXPECT = {
  1: { hp: 60, dialog: false, dialog_index: 0, battle_round: 0, shown: [] },
  3: { dialog: true, dialog_index: 0 },
  4: { dialog: true, dialog_index: 1 },
  5: { dialog: true, dialog_index: 2 },
  6: { dialog: false, dialog_index: 3, shown: ["dialog_closed"] },
  7: { hp: 45, battle_round: 1, battle_log: ["round1"] },
  8: { hp: 25, battle_round: 2, battle_log: ["round1", "round2"] },
  9: {
    hp: 25,
    battle_round: 2,
    shown: [
      "dialog_closed",
      "rescue:aborted in round 2",
      "ensure:battle(round1,round2)hp=25",
      "battle_returned",
    ],
  },
  11: { dialog: true, dialog_index: 0 },
  12: { dialog: true, dialog_index: 1 },
};

function fail(msg) {
  throw new Error(msg);
}

function assertEqual(what, got, want) {
  const a = JSON.stringify(got);
  const b = JSON.stringify(want);
  if (a !== b) fail(`${what}: got ${a}, want ${b}`);
}

// The host's resource manifest: built from the fixture directory at boot, and
// re-read from the snapshot's manifest on restore. Ids are host-assigned and
// deterministic (sorted game-relative keys), never guest-invented.
function scanFixtures(dir) {
  const out = [];
  const walk = (sub) => {
    for (const entry of fs.readdirSync(path.join(dir, sub), { withFileTypes: true })) {
      const rel = sub ? `${sub}/${entry.name}` : entry.name;
      if (entry.isDirectory()) {
        walk(rel);
      } else {
        const key = rel.replace(/\.[^./]+$/, "");
        const bytes = fs.readFileSync(path.join(dir, rel));
        out.push({
          key,
          file: rel,
          kind: path.extname(rel).slice(1),
          bytes: bytes.length,
          sha256: crypto.createHash("sha256").update(bytes).digest("hex"),
        });
      }
    }
  };
  walk("");
  out.sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
  return out.map((r, i) => ({ id: i + 1, ...r, generation: 1 }));
}

// On restore the host must re-resolve every id it handed out. A resource whose
// bytes changed is a different resource: refuse instead of drawing something
// the snapshot never saw.
function reResolve(meta) {
  const problems = [];
  for (const res of meta.resources) {
    const file = path.join(FIXTURES, res.file);
    if (!fs.existsSync(file)) {
      problems.push(`id ${res.id} (${res.key}): file missing`);
      continue;
    }
    const sha = crypto
      .createHash("sha256")
      .update(fs.readFileSync(file))
      .digest("hex");
    if (sha !== res.sha256) {
      problems.push(`id ${res.id} (${res.key}): sha256 changed`);
    }
  }
  if (problems.length) {
    throw new Error(`refusing to restore: ${problems.join("; ")}`);
  }
  for (const res of meta.resources) {
    process.stderr.write(
      `[host] resource id ${res.id} -> ${res.key} (${res.kind}, ${res.bytes} B, sha256=${res.sha256.slice(0, 12)}..., generation ${res.generation})\n`,
    );
  }
  return meta.resources;
}

function resourceIds(records) {
  const ids = new Set();
  for (const rec of records) for (const id of rec.resources ?? []) ids.add(id);
  return [...ids].sort((a, b) => a - b);
}

function checkFrames(records, startStep, label) {
  for (let i = 0; i < records.length; i++) {
    const n = startStep + i; // absolute frame and step number (1-based)
    const rec = records[i];
    assertEqual(`${label}: boundary ${i + 1} is frame ${n}`, rec.frame, n);
    assertEqual(
      `${label}: keys delivered to frame ${n}`,
      rec.keys,
      SCHEDULE[n - 1].keys,
    );
    if (rec.stack.length === 0) fail(`${label}: frame ${n} has no stack`);
    for (const [field, want] of Object.entries(EXPECT[n] ?? {})) {
      assertEqual(`${label}: frame ${n} ${field}`, rec[field], want);
    }
  }
  return records;
}

async function bootGame(sandbox) {
  const table = JSON.stringify(
    Object.fromEntries(sandbox.manifest.map((r) => [r.key, r.id])),
  );
  const prelude = `SUSANOO_RESOURCE_TABLE = ${JSON.stringify(table)}`;
  sandbox.evalRuby(prelude, { file: "(host prelude)" });
  sandbox.evalFile(path.join(SRC, "game", "engine_stub.rb"), "game/engine_stub.rb");
  sandbox.evalFile(path.join(SRC, "game", "rgss_game.rb"), "game/rgss_game.rb");
}

function summary(sandbox) {
  sandbox.evalRuby('puts "SUMMARY " + Susanoo.summary');
}

async function main() {
  fs.mkdirSync(DIR, { recursive: true });
  const sandbox = new Sandbox();
  sandbox.manifest = scanFixtures(FIXTURES);

  switch (mode) {
    case "control": {
      await sandbox.boot();
      bootGame(sandbox);
      for (const { step, keys } of SCHEDULE) {
        sandbox.evalRuby(stepSource(keys), { file: "(host step)", line: step });
        process.stderr.write(`[host] step ${step} keys=${JSON.stringify(keys)}\n`);
      }
      summary(sandbox);
      const records = framesOf(sandbox.stdout.join(""));
      assertEqual("control: frame boundaries", records.length, SCHEDULE.length);
      checkFrames(records, 1, "control");
      sandbox.writeOutput("control");
      break;
    }
    case "save1": {
      await sandbox.boot();
      bootGame(sandbox);
      for (const { step, keys } of SCHEDULE.slice(0, 5)) {
        sandbox.evalRuby(stepSource(keys), { file: "(host step)", line: step });
        process.stderr.write(`[host] step ${step} keys=${JSON.stringify(keys)}\n`);
      }
      const records = framesOf(sandbox.stdout.join(""));
      assertEqual("save1: frame boundaries", records.length, 5);
      checkFrames(records, 1, "save1");
      sandbox.writeOutput("stage1");
      sandbox.snapshot("frames-a", {
        step: 5,
        suspend: "frame fiber suspended at its frame-5 yield, dialog open",
        resources: sandbox.manifest,
        resourceIdsHeldByGuest: resourceIds(records),
      });
      break;
    }
    case "resume2": {
      await sandbox.boot({ initRuby: false });
      const meta = JSON.parse(
        fs.readFileSync(`${DIR}/frames-a.json`, "utf8"),
      );
      reResolve(meta);
      sandbox.restore("frames-a");
      // Stress the restore: a full GC has to scan the suspended fiber's saved
      // stack and its rescue/ensure tags, which now live in restored memory.
      sandbox.evalRuby("GC.start", { file: "(host gc)" });
      for (const { step, keys } of SCHEDULE.slice(5, 8)) {
        sandbox.evalRuby(stepSource(keys), { file: "(host step)", line: step });
        process.stderr.write(`[host] step ${step} keys=${JSON.stringify(keys)}\n`);
      }
      const records = framesOf(sandbox.stdout.join(""));
      assertEqual("resume2: frame boundaries", records.length, 3);
      checkFrames(records, 6, "resume2");
      const ids = resourceIds(records);
      assertEqual(
        "resume2: resource ids still held by the restored guest",
        ids,
        meta.resourceIdsHeldByGuest,
      );
      sandbox.writeOutput("stage2");
      sandbox.snapshot("frames-b", {
        step: 8,
        suspend: "frame fiber suspended inside battle round 2, begin/rescue/ensure live",
        resources: sandbox.manifest,
        resourceIdsHeldByGuest: ids,
      });
      break;
    }
    case "resume3": {
      await sandbox.boot({ initRuby: false });
      const meta = JSON.parse(
        fs.readFileSync(`${DIR}/frames-b.json`, "utf8"),
      );
      reResolve(meta);
      sandbox.restore("frames-b");
      sandbox.evalRuby("GC.start", { file: "(host gc)" });
      for (const { step, keys } of SCHEDULE.slice(8)) {
        sandbox.evalRuby(stepSource(keys), { file: "(host step)", line: step });
        process.stderr.write(`[host] step ${step} keys=${JSON.stringify(keys)}\n`);
      }
      summary(sandbox);
      const records = framesOf(sandbox.stdout.join(""));
      assertEqual("resume3: frame boundaries", records.length, 4);
      checkFrames(records, 9, "resume3");
      const ids = resourceIds(records);
      assertEqual(
        "resume3: resource ids still held by the restored guest",
        ids,
        meta.resourceIdsHeldByGuest,
      );
      sandbox.writeOutput("stage3");
      break;
    }
    case "restore-stale": {
      // Same snapshot, but a resource the host pinned has new bytes: the host
      // must refuse before it touches guest memory.
      const meta = JSON.parse(
        fs.readFileSync(`${DIR}/frames-a.json`, "utf8"),
      );
      const victim = meta.resources[0];
      const file = path.join(FIXTURES, victim.file);
      const original = fs.readFileSync(file);
      fs.writeFileSync(file, Buffer.concat([original, Buffer.from("# tampered\n")]));
      let refused = null;
      try {
        reResolve(meta);
      } catch (e) {
        refused = e.message;
      } finally {
        fs.writeFileSync(file, original);
      }
      if (!refused) fail("restore-stale: the host accepted a stale resource");
      const line = `HOST-REFUSED ${refused}\n`;
      process.stdout.write(line);
      sandbox.writeOutput("restore-stale", line);
      break;
    }
    default:
      fail(`unknown mode ${mode}`);
  }
  process.stderr.write(`[host] mode=${mode} ok (wasm=${WASM})\n`);
}

main().then(
  () => process.exit(0),
  (e) => {
    console.error(e);
    process.exit(1);
  },
);
