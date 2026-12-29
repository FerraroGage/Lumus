/** Decides which microphone hears a person best. Knows nothing about devices, so it can be tested. */

const at = (sorted: number[], part: number) => sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * part))] ?? 0;

/** Points for a run of sound levels, or 0 when nobody speaks in it. A close microphone hears a voice far above
 *  the noise of the room. One that only hums or stays silent gets nothing, however loud it is. */
export function points(levels: number[]): number {
  if (levels.length < 12) return 0;
  const s = [...levels].sort((a, b) => a - b);
  const floor = Math.max(1e-4, at(s, 0.15));
  const top = at(s, 0.92);
  const loud = levels.filter((l) => l > Math.max(0.0015, floor * 2.5)).length;
  if (top < 0.002 || top / floor < 2.5 || loud < Math.max(4, levels.length * 0.08)) return 0;
  return Math.min(40, 20 * Math.log10(top / floor)) + 0.3 * Math.max(0, 60 + 20 * Math.log10(top));
}

/** The one with the most points, or -1. */
export function best(all: number[][]): number {
  const p = all.map(points);
  const most = Math.max(0, ...p);
  return most > 0 ? p.indexOf(most) : -1;
}

/** Records what the PC plays itself, so it would only hear Lumus talk. */
export const isLoop = (name: string) => /stereo ?mix|what u hear|loopback|wave ?out/i.test(name);
/** Turning this one on makes a Bluetooth headset play music like a phone call, so nobody should do it unasked. */
export const isCall = (name: string) => /hands-?free|\bAG Audio\b/i.test(name);
