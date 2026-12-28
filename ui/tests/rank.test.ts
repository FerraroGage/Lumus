import { test } from "node:test";
import assert from "node:assert/strict";
import { billions, pace, quality, sort, speed, type Order, type Traits } from "../src/rank.ts";

const M: Record<string, Traits> = {
  tiny: { kind: 0, size: 0.4e9, params: 0.35, memory: 2 },
  mid: { kind: 0, size: 2.5e9, params: 2, memory: 6 },
  big: { kind: 0, size: 3.5e9, params: 4, memory: 8 },
  moe: { kind: 0, size: 17e9, params: 26, moe: true, memory: 20 },
  huge: { kind: 0, size: 17.5e9, params: 27, memory: 22 },
};
const by = (o: Order, m = M) => sort(Object.keys(m), o, (k) => m[k]);

test("parameters from names", () => {
  for (const [n, b] of [["Gemma 4 E4B", 4], ["gemma-4-E2B-it", 2], ["LFM3 1.7B", 1.7], ["LFM2.5-350M", 0.35], ["Qwen4-35B-A3B", 35], ["E4B", 4], ["99M", 0.099], ["Gemma 4", null], ["8bit-model", null]] as const) assert.equal(billions(n), b, n);
});
test("each order", () => {
  assert.deepEqual(by("speed"), ["tiny", "mid", "big", "moe", "huge"].sort((a, b) => speed(M[b], 35)! - speed(M[a], 35)!));
  assert.equal(by("speed")[0], "tiny");
  assert.deepEqual(by("quality"), ["huge", "moe", "big", "mid", "tiny"]);
  assert.deepEqual(by("size"), ["tiny", "mid", "big", "moe", "huge"]);
  assert.deepEqual(by("memory"), ["tiny", "mid", "big", "moe", "huge"]);
  assert.equal(by("dense")[0], "tiny");
  assert.equal(by("light").at(-1), "huge");
  assert.ok(by("both").indexOf("moe") < by("both").indexOf("huge"));
  assert.deepEqual(by("best"), Object.keys(M));
});
test("a measured speed wins over the estimate and sets the pace", () => {
  const m = { a: { ...M.mid, speed: 4 }, b: { ...M.big, speed: 9 } };
  assert.deepEqual(by("speed", m), ["b", "a"]);
  assert.equal(pace([M.mid]), null);
  assert.equal(pace([{ ...M.mid, speed: 4 }]), 10);
  assert.equal(speed(M.mid, 10), 4);
});
test("what does not fit is last, what is unknown before it, kinds stay apart", () => {
  const m: Record<string, Traits> = { no: { kind: 0, size: 1, params: 99, fit: "no" }, odd: { kind: 0, size: null, params: null }, picture: { kind: 1, size: 1e9, params: 50 }, chat: { kind: 0, size: 1e9, params: 1 } };
  assert.deepEqual(by("quality", m), ["chat", "odd", "picture", "no"]);
  assert.deepEqual(by("size", m), ["picture", "chat", "odd", "no"]);
});
test("quality stays between 1 and 99", () => {
  for (const p of [0.001, 1, 5000]) { const q = quality({ kind: 0, size: 1, params: p })!; assert.ok(q >= 1 && q <= 99); }
});
