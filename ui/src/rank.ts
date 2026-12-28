/** Orders for lists of models. Quality and speed are estimates from a model's size, unless a speed was measured here. */

export interface Traits {
  /** Models of different kinds are not compared for quality or speed. */
  kind: number;
  /** Bytes to download. Null when nobody said. */
  size: number | null;
  /** Billions of parameters, all of them. Null when they say nothing about the quality. */
  params: number | null;
  quality?: number;
  /** Words a second, measured on this device. */
  speed?: number;
  steps?: number;
  /** Only a part of it works on each word. */
  moe?: boolean;
  looped?: boolean; uncensored?: boolean;
  fit?: "great" | "slow" | "no";
  memory?: number; downloads?: number;
}
export type Order = "best" | "speed" | "quality" | "size" | "both" | "dense" | "light" | "memory" | "downloads";
export const ORDERS: Record<Order, { name: string; about: string }> = {
  best: { name: "Recommended", about: "" },
  speed: { name: "Fastest", about: "Quickest answers first." },
  quality: { name: "Best quality", about: "Best answers first." },
  both: { name: "Quality and speed", about: "The best mix of good and quick answers first." },
  dense: { name: "Quality for its size", about: "The most quality for each gigabyte first." },
  light: { name: "Speed for its size", about: "The most speed for each gigabyte first." },
  size: { name: "Smallest download", about: "Smallest download first." },
  memory: { name: "Least memory", about: "Those that need the least memory first." },
  downloads: { name: "Most popular", about: "Most downloads first." },
};
export const ESTIMATED = "Quality is an estimate from the size of a model, not a test. So is speed, until a model has been used here.";

/** Billions of parameters, going by the name. */
export function billions(name: string): number | null {
  const m = name.match(/(?:^|[-_ .])e?(\d+(?:\.\d+)?)(b|m)(?=$|[-_ .])/i);
  return m ? (m[2].toLowerCase() === "m" ? +m[1] / 1000 : +m[1]) : null;
}

/** From 1 to 99. Each doubling of the parameters helps about as much as the one before. */
export function quality(t: Traits): number | null {
  if (t.quality) return t.quality;
  if (!t.params) return null;
  const q = 38 + 11.5 * Math.log2(t.params) + (t.looped ? 5 : 0) - (t.moe ? 4 : 0) - (t.uncensored ? 3 : 0) - (t.steps && t.steps <= 8 ? 4 : 0);
  return Math.min(99, Math.max(1, Math.round(q)));
}

/** At four bits, a billion parameters take about 0.6 GB. */
export const gigabytes = (t: Traits) => (t.size ? t.size / 1e9 : t.params ? t.params * 0.6 : null);
/** What has to be read from memory for each word, or for the whole picture, in GB. */
function work(t: Traits): number | null {
  const g = gigabytes(t);
  return g === null ? null : g * (t.moe ? 0.25 : 1) * (t.looped ? 1.7 : 1) * (t.steps ?? 1);
}
/** GB a second that this device gets through, going by the models that were timed on it. */
export function pace(all: Traits[]): number | null {
  const seen = all.filter((t) => t.speed && work(t)).map((t) => t.speed! * work(t)!).sort((a, b) => a - b);
  return seen.length ? seen[seen.length >> 1] : null;
}
/** Words a second. */
export function speed(t: Traits, rate: number): number | null {
  const w = work(t);
  return t.speed ?? (w ? (rate / w) * (t.fit === "slow" ? 0.3 : 1) : null);
}

/** Above this, more speed hardly matters to someone who reads along. */
const READING = 10;
/** GB a second on a phone or a processor, and on a graphics card. */
const TYPICAL = 35;
export const CARD = 250;
function score(t: Traits, by: Order, rate: number): number | null {
  const q = quality(t), s = speed(t, rate), g = gigabytes(t);
  switch (by) {
    case "speed": return s;
    case "quality": return q;
    case "both": return q !== null && s !== null ? (q * s) / (s + READING) : null;
    case "dense": return q !== null && g ? q / g : null;
    case "light": return s !== null && g ? s / g : null;
    case "size": return g === null ? null : -g;
    case "memory": return t.memory === undefined ? null : -t.memory;
    case "downloads": return t.downloads ?? null;
    case "best": return 0;
  }
}
/** Sorted without changing the order of equals. What does not fit comes last, and before it what cannot be judged. */
export function sort<T>(list: T[], by: Order, traits: (x: T) => Traits, typical = TYPICAL): T[] {
  if (by === "best") return list;
  const seen = list.map((x, i) => ({ x, i, t: traits(x) }));
  const rate = pace(seen.map((a) => a.t)) ?? typical;
  const apart = by !== "size" && by !== "memory" && by !== "downloads";
  return seen
    .map((a) => ({ ...a, s: score(a.t, by, rate) }))
    .sort((a, b) => +(a.t.fit === "no") - +(b.t.fit === "no") || (apart ? a.t.kind - b.t.kind : 0) || +(a.s === null) - +(b.s === null) || (b.s ?? 0) - (a.s ?? 0) || a.i - b.i)
    .map((a) => a.x);
}
