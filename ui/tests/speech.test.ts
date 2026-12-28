import assert from "node:assert/strict";
import { test } from "node:test";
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
