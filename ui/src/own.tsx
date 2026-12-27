import { useState } from "preact/hooks";
import { byId, installed, overview, saveSettings } from "./state";
import { Button, confirm, copy, Dialog } from "./ui";
import type { OwnModel } from "./types";

const NEW: OwnModel = { id: "", name: "", base: null, prompt: "", temperature: null };
const MOODS: { value: number | null; label: string }[] = [{ value: null, label: "As the model likes" }, { value: 0.2, label: "Strict, says the same each time" }, { value: 0.7, label: "Balanced" }, { value: 1.1, label: "Free, more surprises" }];

function Editor({ m, onClose }: { m: OwnModel; onClose: () => void }) {
  const [v, set] = useState(m);
  const all = overview.value!.settings.ownModels;
  const texts = installed.value.filter((x) => x.roles.some((r) => r === "chat" || r === "code"));
  const save = async () => {
    await saveSettings({ ownModels: m.id ? all.map((x) => (x.id === m.id ? v : x)) : [...all, v] });
    onClose();
  };
  return (
    <Dialog title={m.id ? `Change ${m.name}` : "Make your own model"} onClose={onClose}>
      <form class="own-form" onSubmit={(e) => { e.preventDefault(); void save(); }}>
        <label>Name<input value={v.name} placeholder="Latin tutor" maxLength={40} required onInput={(e) => set({ ...v, name: e.currentTarget.value })} /></label>
        <label>Runs on
          <select value={v.base ?? ""} onChange={(e) => set({ ...v, base: e.currentTarget.value || null })}>
            <option value="">Whichever model chats</option>
            {texts.map((x) => <option value={x.id}>{x.name}</option>)}
          </select>
        </label>
        <label>What it should know and how it should act<textarea rows={7} value={v.prompt} placeholder="You teach Latin to beginners. Ask one question at a time and explain every mistake." onInput={(e) => set({ ...v, prompt: e.currentTarget.value })} /></label>
        <label>Answers
          <select value={String(v.temperature)} onChange={(e) => set({ ...v, temperature: e.currentTarget.value === "null" ? null : Number(e.currentTarget.value) })}>
            {[...MOODS, ...(MOODS.some((x) => x.value === v.temperature) ? [] : [{ value: v.temperature, label: `Temperature ${v.temperature}` }])].map((x) => <option value={String(x.value)}>{x.label}</option>)}
          </select>
        </label>
        <footer><Button onClick={onClose}>Cancel</Button><Button kind="primary" type="submit" disabled={!v.name.trim()}>Save</Button></footer>
      </form>
    </Dialog>
  );
}

/** Models the user made: another model with a prompt of its own. */
export function OwnModels() {
  const [open, setOpen] = useState<OwnModel | null>(null);
  const s = overview.value!.settings;
  return (
    <section class="finds own-models">
      <header><h2>Your own models</h2><p>A model you have, with a name and a prompt you write.</p><Button small icon="plus" onClick={() => setOpen(NEW)}>Make one</Button></header>
      {s.ownModels.length > 0 && (
        <ul class="models">
          {s.ownModels.map((m) => (
            <li class="model have" key={m.id}>
              <div class="model-main">
                <h3>{m.name}</h3>
                <p>{m.prompt.length > 140 ? `${m.prompt.slice(0, 140)}…` : m.prompt || "No prompt yet"}</p>
                <p class="facts"><span>{m.base ? byId(m.base)?.name ?? "Its model is gone, so the chat model answers" : "Whichever model chats"}</span><span>Other programs call it <button type="button" class="link" onClick={() => void copy(m.id, "Name copied.")}>{m.id}</button></span></p>
              </div>
              <div class="model-act">
                <Button small kind={s.own === m.id ? "primary" : "plain"} aria-pressed={s.own === m.id} onClick={() => void saveSettings({ own: s.own === m.id ? null : m.id })}>{s.own === m.id ? "Chatting" : "Chat with it"}</Button>
                <Button small onClick={() => setOpen(m)}>Change</Button>
                <Button small kind="quiet" onClick={() => confirm(`Delete ${m.name}?`, "The model behind it stays.", "Delete", () => void saveSettings({ ownModels: s.ownModels.filter((x) => x.id !== m.id), own: s.own === m.id ? null : s.own }))}>Delete</Button>
              </div>
            </li>
          ))}
        </ul>
      )}
      {open && <Editor m={open} onClose={() => setOpen(null)} />}
    </section>
  );
}
