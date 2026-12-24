import { useState } from "preact/hooks";
import { open } from "@tauri-apps/plugin-dialog";
import { act, byId, downloads, overview, saveSettings } from "./state";
import { gb, size } from "./format";
import { Icon, Mark } from "./icons";
import { Button, Switch } from "./ui";
import { FIT, Progress } from "./models";
import type { Picks } from "./types";

const JOBS: { key: keyof Picks; name: string; text: string }[] = [
  { key: "conductor", name: "Chat", text: "Answers you and sends each job to the right model" },
  { key: "coder", name: "Coding", text: "Builds games and apps, and edits files" },
  { key: "image", name: "Pictures", text: "Draws what you describe" },
  { key: "speech", name: "Voice", text: "Reads text out loud" },
  { key: "video", name: "Video", text: "Makes clips of a few seconds. A big download, so it is off for now" },
];

export function Setup() {
  const o = overview.value!;
  const [un, setUn] = useState(false);
  const [off, setOff] = useState<Set<keyof Picks>>(new Set(["video"]));
  const [started, setStarted] = useState(false);
  const picks = un ? o.starterUncensored : o.starter;
  const chosen = JOBS.filter((j) => !off.has(j.key) && picks[j.key]).map((j) => ({ ...j, m: byId(picks[j.key])! }));
  const files = new Map(chosen.filter((c) => !c.m.installed).flatMap((c) => c.m.files.map((f) => [`${f.repo}/${f.path}`, f.size] as const)));
  const total = [...files.values()].reduce((a, b) => a + b, 0);
  const g = o.hardware.gpus[0];
  const tight = o.freeSpace !== null && total + 2e9 > o.freeSpace;
  const finish = () => void saveSettings({ setupDone: true });
  const go = async () => {
    await saveSettings({ conductor: off.has("conductor") ? null : picks.conductor, coder: off.has("coder") ? null : picks.coder, image: off.has("image") ? null : picks.image, speech: off.has("speech") ? null : picks.speech, video: off.has("video") ? null : picks.video });
    const ids = [...new Set(chosen.map((c) => c.m.id))];
    if ((await act("download", { ids })) !== undefined) setStarted(true);
  };
  const list = downloads.value;
  const done = started && list.length > 0 && list.every((d) => d.status === "done");

  return (
    <div class="setup">
      <div class="setup-side" aria-hidden="true"><Mark size={330} lit={started && !done} /></div>
      <main class="setup-main">
        <h1>{started ? (done ? "Everything is ready" : "Getting your models") : "Set up Luminaire"}</h1>
        {!started ? (
          <>
            <p class="lead">Your PC has {g && g.vramMb >= 2048 ? <>an <b>{g.name}</b> with {gb(g.vramMb)}</> : "no separate graphics card"} and {gb(o.hardware.ramMb)} of memory. These models suit it best. You can leave any of them out: Luminaire asks in the chat when it needs one.</p>
            <ul class="picks">
              {JOBS.map((j) => {
                const m = byId(picks[j.key]);
                if (!m) return null;
                const on = !off.has(j.key);
                return (
                  <li class={on ? "" : "off"}>
                    <Switch label={`Get the ${j.name.toLowerCase()} model`} on={on} onChange={(v) => { const n = new Set(off); if (v) n.delete(j.key); else n.add(j.key); setOff(n); }} />
                    <div><b>{j.name}</b><span>{j.text}</span></div>
                    <div class="picks-m"><b>{m.name}</b><span>{m.installed ? "Already on this PC" : `${size(m.size)}, ${FIT[m.fit].toLowerCase()}`}</span></div>
                  </li>
                );
              })}
            </ul>
            <label class="toggle"><Switch label="Use an uncensored chat model" on={un} onChange={setUn} /><span>Use an uncensored chat model<small>It answers things other models refuse. You are responsible for how you use it.</small></span></label>
            <p class="where">Saved in <span class="selectable">{o.settings.modelsDir}</span> <button type="button" class="link" onClick={async () => { const p = (await open({ directory: true })) as string | null; if (p) await saveSettings({ modelsDir: p }); }}>Change</button></p>
            {tight && <p class="err">This needs {size(total)} and only {size(o.freeSpace!)} is free. Turn one off or choose another disk.</p>}
            <div class="acts">
              <Button kind="primary" disabled={!chosen.length || tight} onClick={() => void go()}>{total ? `Download ${size(total)}` : "Continue"}</Button>
              <Button kind="quiet" onClick={finish}>Skip, I will choose myself</Button>
            </div>
          </>
        ) : (
          <>
            <p class="lead">{done ? "You can unplug from the internet now. Everything runs on this PC." : "You can start using Luminaire while these finish. Closing it pauses them."}</p>
            <div class="setup-dl">{list.map((d) => <div key={d.id}><b>{d.name}</b>{d.status === "done" ? <span class="have-it"><Icon name="check" size={15} />Ready</span> : <Progress d={d} />}</div>)}</div>
            <div class="acts"><Button kind="primary" onClick={finish}>{done ? "Start" : "Continue in the background"}</Button></div>
          </>
        )}
      </main>
    </div>
  );
}
