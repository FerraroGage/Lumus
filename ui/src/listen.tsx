import { useEffect, useRef, useState } from "preact/hooks";
import { act, call, models, overview, toast } from "./state";
import { size } from "./format";
import { confirm, IconButton } from "./ui";

const RATE = 16000;
const LONGEST = 10 * 60_000;

/** A plain WAV file, base64 encoded for the trip to the core. */
export function wav(sound: Float32Array, rate = RATE): string {
  const b = new DataView(new ArrayBuffer(44 + sound.length * 2));
  const word = (at: number, t: string) => [...t].forEach((c, i) => b.setUint8(at + i, c.charCodeAt(0)));
  word(0, "RIFF");
  b.setUint32(4, 36 + sound.length * 2, true);
  word(8, "WAVEfmt ");
  b.setUint32(16, 16, true);
  b.setUint16(20, 1, true);
  b.setUint16(22, 1, true);
  b.setUint32(24, rate, true);
  b.setUint32(28, rate * 2, true);
  b.setUint16(32, 2, true);
  b.setUint16(34, 16, true);
  word(36, "data");
  b.setUint32(40, sound.length * 2, true);
  sound.forEach((s, i) => b.setInt16(44 + i * 2, Math.max(-1, Math.min(1, s)) * 32767, true));
  const all = new Uint8Array(b.buffer);
  let text = "";
  for (let i = 0; i < all.length; i += 0x8000) text += String.fromCharCode(...all.subarray(i, i + 0x8000));
  return btoa(text);
}

/** Press to speak, press again to have it written down. */
export function Mic({ onText, disabled }: { onText: (t: string) => void; disabled?: boolean }) {
  const [state, setState] = useState<"off" | "on" | "busy">("off");
  const rec = useRef<MediaRecorder | null>(null);
  const here = useRef(true);
  const end = () => {
    const r = rec.current;
    if (r && r.state !== "inactive") r.stop();
  };
  useEffect(() => () => { here.current = false; end(); }, []);

  const begin = async () => {
    if (!overview.value!.inUse.listen) {
      const m = models.value.find((x) => x.roles.includes("listen"));
      if (!m) return;
      return confirm("Get dictation?", `${m.name} writes down what you say, on this PC. It is a download of ${size(m.size)}.`, "Get it", async () => {
        if ((await act("download", { ids: [m.id] })) !== undefined) toast("Downloading. Progress is on the Models page.");
      });
    }
    let mic: MediaStream;
    try {
      mic = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1 } });
    } catch {
      return toast("Lumus cannot use the microphone. Allow it in Windows under Privacy, Microphone, and check that one is plugged in.", true);
    }
    const r = new MediaRecorder(mic);
    const parts: Blob[] = [];
    r.ondataavailable = (e) => parts.push(e.data);
    const last = setTimeout(end, LONGEST);
    r.onstop = async () => {
      clearTimeout(last);
      for (const t of mic.getTracks()) t.stop();
      rec.current = null;
      if (!here.current) return;
      setState("busy");
      try {
        const c = new AudioContext({ sampleRate: RATE });
        const b = await c.decodeAudioData(await new Blob(parts).arrayBuffer());
        void c.close();
        const text = await call<string>("hear", { wav: wav(b.getChannelData(0)) });
        if (text) onText(text);
        else toast("Nothing was heard. Speak a little closer to the microphone.");
      } catch (e) {
        toast(String(e), true);
      }
      if (here.current) setState("off");
    };
    rec.current = r;
    r.start();
    setState("on");
  };
  return (
    <span class={`mic ${state}`}>
      <IconButton icon={state === "on" ? "stop" : "mic"} label={state === "on" ? "Stop and write it down" : state === "busy" ? "Writing it down" : "Speak"} disabled={state === "busy" || (disabled && state === "off")} onClick={() => (state === "on" ? end() : void begin())} />
    </span>
  );
}
