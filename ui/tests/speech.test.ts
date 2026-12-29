import assert from "node:assert/strict";
import { test } from "node:test";
import { best, isCall, isLoop, points } from "../src/hears.ts";
import { Finder, PIECE, type Found } from "../src/live/speech.ts";

const noise = (loud: number) => Float32Array.from({ length: PIECE }, (_, i) => loud * (i % 2 ? 1 : -1));
const run = (f: Finder, loud: number, n: number, speaking = false) => {
  const out: NonNullable<Found>[] = [];
  for (let i = 0; i < n; i++) {
    const r = f.add(noise(loud), speaking);
    if (r) out.push(r);
  }
  return out;
};

test("finds a sentence and keeps its start", () => {
  const f = new Finder();
  assert.deepEqual(run(f, 0.002, 40), []);
  assert.deepEqual(run(f, 0.1, 30).map((r) => r.type), ["start", "sure"]);
  const [end] = run(f, 0.002, 40);
  assert.equal(end?.type, "end");
  if (end?.type !== "end") return;
  assert.equal(end.over, false);
  assert.ok(end.sound.length > 35 * PIECE, "the moment before it is in there too");
});

test("a click of the mouse is no speech", () => {
  const f = new Finder();
  run(f, 0.002, 40);
  assert.deepEqual(run(f, 0.2, 1), []);
  assert.deepEqual(run(f, 0.002, 40), []);
  run(f, 0.2, 4);
  assert.deepEqual(run(f, 0.002, 40).map((r) => r.type), ["nothing"]);
});

test("gets used to a fan", () => {
  const f = new Finder();
  run(f, 0.013, 1500);
  assert.equal(f.hearing, false);
  assert.deepEqual(run(f, 0.013, 100), []);
  assert.equal(run(f, 0.15, 10)[0]?.type, "start");
});

test("its own voice has to be talked over louder, and that is remembered", () => {
  const f = new Finder();
  run(f, 0.002, 40);
  assert.deepEqual(run(f, 0.018, 20, true), []);
  assert.equal(run(f, 0.1, 20, true)[0]?.type, "start");
  const end = run(f, 0.002, 40, false)[0];
  assert.ok(end?.type === "end" && end.over);
});

test("hears a quiet microphone in a quiet room", () => {
  const f = new Finder();
  run(f, 0.0004, 60);
  assert.deepEqual(run(f, 0.007, 30).map((r) => r.type), ["start", "sure"]);
});

test("finds the microphone that is closest to the voice", () => {
  // Levels as they come while somebody speaks: words with gaps in between.
  const voice = (loud: number, floor: number) => Array.from({ length: 100 }, (_, i) => floor + (i % 10 < 6 ? loud * (0.6 + (i % 4) / 10) : 0));
  const flat = (l: number) => Array.from({ length: 100 }, (_, i) => l * (1 + (i % 3) / 50));
  assert.equal(best([flat(0), voice(0.004, 0.0015), voice(0.06, 0.0008)]), 2, "a headset beats a webcam across the room");
  assert.equal(best([flat(0.09), voice(0.02, 0.001)]), 1, "a loud hum is no voice");
  assert.equal(best([flat(0), flat(0.0004)]), -1, "nobody spoke");
  assert.equal(best([]), -1);
  assert.equal(points([0, 0, 0.2]), 0, "too short to tell");
  assert.ok(isLoop("Stereo Mix (Realtek Audio)") && !isLoop("Microphone (Yeti Stereo Microphone)"));
  assert.ok(isCall("Headset (WH-1000XM4 Hands-Free AG Audio)") && !isCall("Microphone (HyperX QuadCast)"));
});
