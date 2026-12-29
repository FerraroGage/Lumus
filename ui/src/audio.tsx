import type { ComponentType, ComponentChildren } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { saveSettings, toast } from "./state";
import { Button } from "./ui";
import { best, isLoop, points } from "./hears";
import { devices, meters, playThrough, usual, whyDeaf } from "./sound";
import type { Device, Settings, SoundSet } from "./types";

type LineOf = ComponentType<{ name: string; text?: ComponentChildren; words?: string; tall?: boolean; children?: ComponentChildren }>;
const wide = (l: number) => `${Math.min(100, Math.max(0, ((60 + 20 * Math.log10(Math.max(1e-6, l))) / 55) * 100))}%`;

/** Two soft notes, to hear where the sound comes out. */
async function chime(speaker: Device | null) {
  const c = new AudioContext();
  await playThrough(c, speaker);
  await c.resume();
  [523.25, 783.99].forEach((f, i) => {
    const o = c.createOscillator(), g = c.createGain(), at = c.currentTime + 0.05 + i * 0.22;
    o.frequency.value = f;
    g.gain.setValueAtTime(0, at);
    g.gain.linearRampToValueAtTime(0.22, at + 0.02);
    g.gain.exponentialRampToValueAtTime(0.001, at + 0.7);
    o.connect(g).connect(c.destination);
    o.start(at);
    o.stop(at + 0.75);
  });
  setTimeout(() => void c.close(), 1600);
}

export function Audio({ s, Line }: { s: Settings; Line: LineOf }) {
  const [mics, setMics] = useState<Device[]>([]);
  const [outs, setOuts] = useState<Device[]>([]);
  const [win, setWin] = useState({ mic: "", out: "" });
  const [test, setTest] = useState<{ list: Device[]; all: boolean } | null>(null);
  const [said, setSaid] = useState("");
  const bars = useRef<HTMLDivElement>(null);
  const over = useRef<() => void>(() => {});
  const snd = s.sound;
  const set = (v: Partial<SoundSet>) => saveSettings({ sound: { ...snd, ...v } });

  const look = async () => {
    try {
      const [m, o, wm, wo] = await Promise.all([devices("audioinput"), devices("audiooutput"), usual("audioinput"), usual("audiooutput")]);
      setMics(m); setOuts(o); setWin({ mic: wm, out: wo });
      return m;
    } catch { return []; }
  };
  useEffect(() => {
    void look();
    const f = () => void look();
    navigator.mediaDevices?.addEventListener?.("devicechange", f);
    return () => { navigator.mediaDevices?.removeEventListener?.("devicechange", f); over.current(); };
  }, []);
  const named = mics.some((m) => m.name);
  /** Windows and the web view only tell the names once the microphone may be used. */
  const allow = async () => {
    try {
      for (const t of (await navigator.mediaDevices.getUserMedia({ audio: true })).getTracks()) t.stop();
      return await look();
    } catch (e) {
      toast(whyDeaf(e), true);
      return null;
    }
  };

  /** Listens with one microphone, or with all of them to find the best. */
  const listen = async (all: boolean) => {
    if (test) return over.current();
    setSaid("");
    const known = named ? mics : await allow();
    if (!known) return;
    const mine = known.filter((m) => m.id === snd.mic?.id || m.name === snd.mic?.name).slice(0, 1);
    const first = mine.length ? mine : known.filter((m) => m.name === win.mic).slice(0, 1);
    // One that records what the PC plays would win as soon as music is on.
    const list = all ? known.filter((m) => !isLoop(m.name)) : first.length ? first : known.slice(0, 1);
    if (!list.length) return toast("No microphone is plugged in, or Windows does not see it.", true);
    const heard: number[][] = [];
    const m = await meters(list, (levels) => levels.forEach((l, i) => {
      (heard[i] ??= []).push(l);
      const b = bars.current?.children[i]?.querySelector<HTMLElement>("i");
      if (b) b.style.width = wide(l);
    }));
    if (!m.list.length) { m.end(); return toast("The microphone did not open. Another program may keep it to itself.", true); }
    setTest({ list: m.list, all });
    const end = () => {
      clearTimeout(t);
      over.current = () => {};
      m.end();
      setTest(null);
      const i = best(heard);
      if (all) {
        const d = m.list[i];
        if (!d) return setSaid("None of them heard you. Check that the microphone is not muted, on the cable or in Windows, and try again.");
        setSaid(`${d.name} hears you best, so Lumus uses it from now on.`);
        void set({ auto: true, mic: d });
      } else setSaid(points(heard[0] ?? []) > 0 ? `${m.list[0].name} hears you.` : `${m.list[0].name} did not hear you. Let Lumus find the right one, or pick another.`);
    };
    const t = setTimeout(end, all ? 6000 : 5000);
    over.current = end;
  };

  const gone = (d: Device | null, list: Device[]) => d && named && !list.some((x) => x.id === d.id || x.name === d.name);
  const value = (d: Device | null, list: Device[]) => (d ? (list.find((x) => x.id === d.id) ?? list.find((x) => x.name === d.name) ?? d).id : "");
  const options = (d: Device | null, list: Device[]) => [...list, ...(gone(d, list) || (d && !named) ? [d!] : [])].filter((x) => x.name);
  const mic = snd.auto ? "auto" : value(snd.mic, mics);
  const usedMic = snd.auto && snd.mic && !gone(snd.mic, mics) ? snd.mic.name : win.mic;
  return <>
    <Line name="Microphone" words="input headset dictation hear device automatic detect" text={
      gone(snd.mic, mics) && !snd.auto ? `${snd.mic!.name} is not plugged in, so Lumus uses what Windows uses${win.mic ? `: ${win.mic}` : ""}.`
        : snd.auto ? `Lumus finds the one that hears you.${usedMic ? ` Right now that is ${usedMic}.` : ""} When live mode hears nothing, it listens with the others for a few seconds.`
          : "For dictation and live mode."}>
      <select class="card" aria-label="Microphone" value={mic} onChange={(e) => { const v = e.currentTarget.value; setSaid(""); void set(v === "auto" ? { auto: true, mic: null } : { auto: false, mic: options(snd.mic, mics).find((m) => m.id === v) ?? null }); }}>
        <option value="auto">Find it by itself</option>
        <option value="">What Windows uses{win.mic ? ` (${win.mic})` : ""}</option>
        {options(snd.mic, mics).map((m) => <option value={m.id}>{m.name}</option>)}
      </select>
    </Line>
    <Line name="Try the microphone" words="test level input find detect hear" tall text={test ? (test.all ? "Speak now, for example what you did today. Lumus listens with all of them at once." : "Speak now. The bar has to move.") : said || "Find my microphone listens with all of them while you speak, and takes the one that hears you best. Nothing is recorded."}>
      {test && <div ref={bars} class="hear-bars">{test.list.map((d) => <div key={d.id}><span>{d.name}</span><b><i /></b></div>)}</div>}
      <div class="acts">
        {(!test || test.all) && <Button small kind="primary" icon={test ? "stop" : "mic"} onClick={() => void listen(true)}>{test ? "That is enough" : "Find my microphone"}</Button>}
        {(!test || !test.all) && <Button small onClick={() => void listen(false)}>{test ? "Stop" : "Test the one in use"}</Button>}
      </div>
    </Line>
    <Line name="Speakers" words="output headphones sound volume device" text={gone(snd.speaker, outs) ? `${snd.speaker!.name} is not plugged in, so the sound comes from what Windows uses.` : "For live mode, reading aloud and videos."}>
      {outs.some((o) => o.name) ? <select class="card" aria-label="Speakers" value={value(snd.speaker, outs)} onChange={(e) => void set({ speaker: options(snd.speaker, outs).find((o) => o.id === e.currentTarget.value) ?? null })}>
        <option value="">What Windows uses{win.out ? ` (${win.out})` : ""}</option>
        {options(snd.speaker, outs).map((o) => <option value={o.id}>{o.name}</option>)}
      </select> : <Button small onClick={() => void allow()}>Show my speakers</Button>}
      <Button small icon="play" onClick={() => void chime(snd.speaker)}>Play a sound</Button>
    </Line>
  </>;
}
