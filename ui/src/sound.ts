import { best, isCall, isLoop } from "./hears";
import type { Device, SoundSet } from "./types";

export type { Device, SoundSet };
type Kind = "audioinput" | "audiooutput";

/** What is plugged in. Names stay empty until the microphone was allowed once. */
export async function devices(kind: Kind): Promise<Device[]> {
  const all = await navigator.mediaDevices.enumerateDevices();
  // Chrome lists the two that Windows picked a second time.
  return all.filter((d) => d.kind === kind && d.deviceId && d.deviceId !== "default" && d.deviceId !== "communications").map((d) => ({ id: d.deviceId, name: d.label.replace(/ \([0-9a-f]{4}:[0-9a-f]{4}\)$/, "") }));
}
/** What Windows uses at the moment. */
export async function usual(kind: Kind): Promise<string> {
  const d = (await navigator.mediaDevices.enumerateDevices()).find((d) => d.kind === kind && d.deviceId === "default");
  return (d?.label ?? "").replace(/^[^-]+ - /, "").replace(/ \([0-9a-f]{4}:[0-9a-f]{4}\)$/, "");
}
/** Finds a device again, also when it got another number since. */
async function current(kind: Kind, d: Device | null): Promise<string | null> {
  if (!d) return null;
  const all = await devices(kind);
  return (all.find((x) => x.id === d.id) ?? all.find((x) => x.name && x.name === d.name))?.id ?? null;
}

/** Opens the chosen microphone, or the one of Windows when that is not there. */
export async function openMic(s: SoundSet, how: MediaTrackConstraints): Promise<MediaStream> {
  const id = await current("audioinput", s.mic).catch(() => null);
  if (id) {
    try {
      return await navigator.mediaDevices.getUserMedia({ audio: { ...how, deviceId: { exact: id } } });
    } catch (e) {
      console.warn("the chosen microphone did not open", e);
    }
  }
  return navigator.mediaDevices.getUserMedia({ audio: how });
}
export const nameOf = (s: MediaStream): Device => {
  const t = s.getAudioTracks()[0];
  return { id: t?.getSettings().deviceId ?? "", name: (t?.label ?? "").replace(/^(Default|Communications) - /, "").replace(/ \([0-9a-f]{4}:[0-9a-f]{4}\)$/, "") };
};
/** What to tell the user when no microphone opens. */
export function whyDeaf(e: unknown): string {
  const n = (e as DOMException)?.name;
  if (n === "NotFoundError") return "No microphone is plugged in, or Windows does not see it.";
  if (n === "NotReadableError") return "Another program keeps the microphone to itself. Close it, or pick another one in Settings, under Sound.";
  return "Lumus cannot use the microphone. Turn it on in Windows under Privacy & security, Microphone, also for desktop apps.";
}

/** Sends the sound of a player or of an AudioContext to the chosen speaker. */
export async function playThrough(out: unknown, speaker: Device | null): Promise<void> {
  const o = out as { setSinkId?: (id: string) => Promise<void> };
  if (!o.setSinkId) return;
  try {
    await o.setSinkId((await current("audiooutput", speaker)) ?? "");
  } catch (e) {
    console.warn("the chosen speaker is not used", e);
  }
}

/** As they are, so the levels can be compared. */
const RAW: MediaTrackConstraints = { echoCancellation: false, noiseSuppression: false, autoGainControl: false };
const EVERY = 50;

/** How loud some microphones are right now, until `end` is called. Those that do not open are left out. */
export async function meters(list: Device[], on: (levels: number[]) => void): Promise<{ list: Device[]; end: () => void }> {
  const open = await Promise.allSettled(list.map((d) => navigator.mediaDevices.getUserMedia({ audio: { ...RAW, deviceId: { exact: d.id } } })));
  const good = open.flatMap((o, i) => (o.status === "fulfilled" ? [{ d: list[i], s: o.value }] : []));
  const ctx = new AudioContext();
  const ears = good.map(({ s }) => {
    const a = ctx.createAnalyser();
    a.fftSize = 2048;
    ctx.createMediaStreamSource(s).connect(a);
    return a;
  });
  void ctx.resume();
  const b = new Float32Array(2048);
  const t = setInterval(() => on(ears.map((a) => {
    a.getFloatTimeDomainData(b);
    // The middle of the wave is not always at zero, and that is no sound.
    let sum = 0, mean = 0;
    for (const x of b) mean += x;
    mean /= b.length;
    for (const x of b) sum += (x - mean) ** 2;
    return Math.sqrt(sum / b.length);
  })), EVERY);
  return { list: good.map((g) => g.d), end: () => { clearInterval(t); for (const g of good) for (const x of g.s.getTracks()) x.stop(); void ctx.close(); } };
}

/** Listens with every microphone at once while the user speaks, and gives back the one that hears best.
 *  `quietly` leaves alone what would disturb somebody who did not ask for this. */
export async function findMic(millis: number, quietly: boolean, on: (list: Device[], levels: number[]) => void, stop?: AbortSignal): Promise<Device | null> {
  let all = (await devices("audioinput")).filter((d) => !isLoop(d.name));
  if (quietly && all.some((d) => !isCall(d.name))) all = all.filter((d) => !isCall(d.name));
  if (!all.length) return null;
  const heard: number[][] = [];
  let list: Device[] = [];
  const m = await meters(all, (l) => { l.forEach((x, i) => (heard[i] ??= []).push(x)); on(list, l); });
  list = m.list;
  const began = performance.now();
  try {
    while (performance.now() - began < millis && !stop?.aborted) {
      await new Promise((r) => setTimeout(r, 200));
      // Two seconds are enough once somebody clearly speaks.
      if (quietly && performance.now() - began > 2200 && best(heard) >= 0) break;
    }
  } finally {
    m.end();
  }
  if (stop?.aborted) return null;
  return list[best(heard)] ?? null;
}
