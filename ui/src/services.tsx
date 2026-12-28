import { useState } from "preact/hooks";
import { act, call, overview, refresh, saveSettings, toast } from "./state";
import { Sign } from "./brands";
import { Working } from "./doing";
import { Button, Dialog, Menu } from "./ui";
import type { Service, Settings } from "./types";

/** Asks for the key of a service. Nothing is kept until the service has accepted it. */
function Join({ s, onDone }: { s: Service; onDone: () => void }) {
  const [key, setKey] = useState("");
  const [url, setUrl] = useState(s.joined?.url ?? (s.ownAddress ? "http://localhost:3001/v1" : ""));
  const [wait, setWait] = useState(false);
  const [err, setErr] = useState("");
  const keyless = !s.keys;
  const go = async () => {
    setWait(true);
    setErr("");
    try {
      await call("join_service", { id: s.id, key: key.trim() || null, url: s.ownAddress ? url.trim() : null });
      await refresh();
      toast(s.kind === "voice" ? `${s.name} reads aloud from now on.` : `${s.name} is connected.`);
      onDone();
    } catch (e) {
      setErr(String(e));
      setWait(false);
    }
  };
  return (
    <Dialog title={`Connect ${s.name}`} onClose={onDone}>
      <form class="form" onSubmit={(e) => { e.preventDefault(); void go(); }}>
        <div class="join-head"><Sign id={s.id} name={s.name} size={26} /><p>{s.about}</p></div>
        {!keyless && (
          <ol class="steps-text">
            <li><button type="button" class="link" onClick={() => void act("open_link", { url: s.keys })}>{s.ownAddress ? "See how to set it up" : `Open the key page of ${s.name}`}</button>{s.ownAddress ? "" : " and sign in there."}</li>
            <li>{s.ownAddress ? "Start it, and copy its key." : "Make a key and copy it."}</li>
            <li>Paste it here.</li>
          </ol>
        )}
        {s.ownAddress && <label>Address<input value={url} onInput={(e) => setUrl(e.currentTarget.value)} /></label>}
        {!keyless && <label>Key<input type="password" autocomplete="off" autofocus value={key} onInput={(e) => setKey(e.currentTarget.value)} /></label>}
        <p class="note"><b>What they see:</b> {s.kind === "voice" ? "" : "The questions you send there, with the chat around them and what Lumus remembers about you. "}{s.privacy}</p>
        {!keyless && <p class="hint">The key is stored encrypted for your Windows account and only sent to {s.name}.</p>}
        {err && <div class="err" role="alert">{err}</div>}
        <div class="acts"><Button kind="primary" type="submit" disabled={wait || (!keyless && !s.ownAddress && !key.trim())}>{wait && <Working doing="connect" size={16} />}{wait ? "Checking the key" : "Connect"}</Button></div>
      </form>
    </Dialog>
  );
}

const WHEN: { value: Settings["cloud"]; label: string; text: string }[] = [
  { value: "picked", label: "Only when I pick them", text: "Choose them under Models, or with Try again below an answer. Everything else stays on this PC." },
  { value: "hard", label: "For hard questions", text: "Easy ones stay on this PC. Hard ones go to the services, one after the other when one has had enough for the day. If none answers, your own models do." },
  { value: "all", label: "For every chat", text: "The services answer everything, one after the other when one has had enough for the day. If none answers, your own models do." },
];

const rest = (s: number) => (s < 90 ? "It takes a break for a minute." : s < 5400 ? `It had enough for now and rests for ${Math.round(s / 60)} minutes.` : `It had enough for today and rests for ${Math.round(s / 3600)} hours.`);

/** Free AI services and voices on the internet. */
export function Services() {
  const o = overview.value!;
  const [open, setOpen] = useState<Service | null>(null);
  const joined = o.services.filter((s) => s.joined);
  const free = o.services.filter((s) => !s.joined);
  const chats = joined.filter((s) => s.kind === "chat");
  const when = WHEN.find((w) => w.value === o.settings.cloud)!;
  const model = async (s: Service, id: string) => { await act("pick_service_model", { id: s.id, model: id }); await refresh(); };
  const leave = async (s: Service) => { await act("leave_service", { id: s.id }); await refresh(); toast(`${s.name} is off, and its key is deleted.`); };
  const speech = o.settings.speech;
  return (
    <section>
      <h2>Free AI services</h2>
      <p class="hint">Bigger models than your PC can run, and lifelike voices, on the free plans of others. What you send there leaves this PC.</p>
      {chats.length > 0 && (
        <div class="line"><div><b>When to use them</b><p>{when.text}</p></div><div class="line-act">
          <select aria-label="When to use them" value={o.settings.cloud} onChange={(e) => void saveSettings({ cloud: e.currentTarget.value as Settings["cloud"] })}>{WHEN.map((w) => <option value={w.value}>{w.label}</option>)}</select>
        </div></div>
      )}
      {joined.map((s) => (
        <div class="line signed" key={s.id}>
          <Sign id={s.id} name={s.name} />
          <div>
            <b>{s.name}</b><span class="have-it">On</span>
            <p>{s.resting ? <span class="warn">{rest(s.resting)}</span> : s.kind === "voice" ? (speech === `cloud:${s.id}` ? "Reads aloud." : "Connected, but another voice reads aloud.") : s.privacy}</p>
          </div>
          <div class="line-act">
            {s.joined!.models.length > 0 && <select aria-label={s.kind === "voice" ? `Voice of ${s.name}` : `Model of ${s.name}`} value={s.joined!.model} onChange={(e) => void model(s, e.currentTarget.value)}>{s.joined!.models.map((m) => <option value={m.id}>{m.name || m.id}</option>)}</select>}
            {s.kind === "voice" && speech !== `cloud:${s.id}` && <Button small onClick={() => void saveSettings({ speech: `cloud:${s.id}` })}>Use it</Button>}
            <Menu icon="dots" label={`More for ${s.name}`} size={17} items={() => [
              { icon: "key", label: "Change the key", run: () => setOpen(s) },
              { icon: "x", label: "Disconnect", bad: true, run: () => void leave(s) },
            ]} />
          </div>
        </div>
      ))}
      <div class="tiles">
        {free.map((s) => (
          <button type="button" class="tile" key={s.id} onClick={() => setOpen(s)}>
            <Sign id={s.id} name={s.name} /><span><b>{s.name}</b><small>{s.about}</small></span>
          </button>
        ))}
      </div>
      {open && <Join s={open} onDone={() => setOpen(null)} />}
    </section>
  );
}
