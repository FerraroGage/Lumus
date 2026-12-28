import { useEffect, useRef, useState } from "preact/hooks";
import { act, call, models, overview, toast } from "./state";
import { size } from "./format";
import { confirm, IconButton } from "./ui";
import { wav } from "./wav";

const RATE = 16000;
const LONGEST = 10 * 60_000;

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

/** Checks for the dictation model and the microphone before something that needs both is turned on. */
export async function needMic(then: () => void) {
  const missing = (["listen", "speech"] as const).filter((r) => !overview.value!.inUse[r]).map((r) => models.value.find((m) => m.roles.includes(r))).filter((m) => m !== undefined);
  if (missing.length) {
    const names = missing.map((m) => m.name).join(" and ");
    return confirm("Get what it needs first?", `Live mode listens and speaks with ${names}, on this PC. That is a download of ${size(missing.reduce((n, m) => n + m.size, 0))}. Turn live mode on again when it is done.`, "Get it", async () => {
      if ((await act("download", { ids: missing.map((m) => m.id) })) !== undefined) toast("Downloading. Progress is on the Models page.");
    });
  }
  try {
    // Windows asks for the microphone here, where the question can be clicked.
    for (const t of (await navigator.mediaDevices.getUserMedia({ audio: true })).getTracks()) t.stop();
  } catch {
    return toast("Lumus cannot use the microphone. Allow it in Windows under Privacy, Microphone, and check that one is plugged in.", true);
  }
  then();
}
