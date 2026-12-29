import type { ComponentChildren } from "preact";
import { createContext } from "preact";
import { useContext, useEffect, useRef, useState } from "preact/hooks";
import { open } from "@tauri-apps/plugin-dialog";
import { act, call, overview, refresh, saveSettings, settings, toast, update, updateReady } from "./state";
import { Button, Choice, confirm, copy, Dialog, Field, IconButton, Switch } from "./ui";
import { base, gb } from "./format";
import { Icon } from "./icons";
import { needMic } from "./listen";
import { Audio } from "./audio";
import { COLORS } from "./look";
import { useSlide } from "./motion";
import { goTo, section, SECTIONS, type Section } from "./sections";
import type { Backend, Can, Live, Look, Motion, Settings, Shortcut, Update } from "./types";

/** What is typed into the search box. Lines that do not have the words stay away. */
const Ask = createContext("");
const has = (ask: string, ...texts: unknown[]) => {
  const all = texts.map((t) => (typeof t === "string" ? t : "")).join(" ").toLowerCase();
  return ask.toLowerCase().split(/\s+/).every((w) => all.includes(w));
};
/** `words` helps to find a line whose text is not plain. */
const Line = ({ name, text, words, tall, children }: { name: string; text?: ComponentChildren; words?: string; tall?: boolean; children?: ComponentChildren }) => {
  if (!has(useContext(Ask), name, text, words)) return null;
  return tall
    ? <div class="line tall"><div><b>{name}</b>{text && <p>{text}</p>}</div>{children}</div>
    : <div class="line"><div><b>{name}</b>{text && <p>{text}</p>}</div><div class="line-act">{children}</div></div>;
};
const Toggle = ({ name, text, words, on, set, disabled }: { name: string; text?: ComponentChildren; words?: string; on: boolean; set: (v: boolean) => void; disabled?: boolean }) => (
  <Line name={name} text={text} words={words}><Switch label={name} on={on} disabled={disabled} onChange={set} /></Line>
);
const Pick = <T extends string | number>({ name, value, options, set }: { name: string; value: T; options: { value: T; label: string }[]; set: (v: T) => void }) => (
  <select aria-label={name} value={value} onChange={(e) => set((typeof value === "number" ? Number(e.currentTarget.value) : e.currentTarget.value) as T)}>{options.map((o) => <option value={o.value}>{o.label}</option>)}</select>
);
const CAN: { key: keyof Can; name: string; text: string }[] = [
  { key: "editFiles", name: "Change files", text: "Only inside the folder a chat works in." },
  { key: "runCommands", name: "Run commands", text: "It asks you before each one, unless you change that below." },
  { key: "draw", name: "Make pictures", text: "" },
  { key: "film", name: "Make videos", text: "" },
  { key: "speak", name: "Read aloud", text: "" },
  { key: "changePrompt", name: "Change its own system prompt", text: "Tell it in a chat how to behave from now on. It writes the new prompt and you approve it, unless you change that below." },
];
const FREE: { key: "commands" | "sites" | "prompt"; name: string; text: string }[] = [
  { key: "commands", name: "Run commands without asking", text: "Commands are not limited to the chat's folder. They can change or delete anything your account can." },
  { key: "sites", name: "Open websites without asking", text: "It still asks before it sends something there or downloads a file." },
  { key: "prompt", name: "Change its system prompt without asking", text: "When you tell it in a chat how to behave. You can go back to the original under Chat." },
];
const CTX = [8192, 16384, 32768, 65536, 131072];
const Ctx = ({ value, onChange, label }: { value: number; onChange: (n: number) => void; label: string }) => (
  <select aria-label={label} value={value} onChange={(e) => onChange(Number(e.currentTarget.value))}>
    {[...new Set([...CTX, value])].sort((a, b) => a - b).map((n) => <option value={n}>{n.toLocaleString("en-US")} tokens</option>)}
  </select>
);
const ENGINE: Record<Backend, string> = { auto: "Automatic", vulkan: "Vulkan (any graphics card)", cuda: "CUDA (NVIDIA only)", cpu: "CPU only" };


const ACCENTS = ["#c2562f", "#c98a1b", "#5d8a3f", "#2f8f83", "#2f7bbf", "#6a5acd", "#b0468f", "#c4405a"];

function Looks({ s }: { s: Settings }) {
  const set = (l: Partial<Look>) => void saveSettings({ look: { ...s.look, ...l } });
  const l = s.look;
  return (
    <>
      <Line name="Light" text="Or pull the chain of the lamp in the corner." words="dark theme look mode"><Choice label="Light" value={s.theme} onChange={(theme) => void saveSettings({ theme })} options={[{ value: "system", label: "Same as Windows" }, { value: "light", label: "Light" }, { value: "dark", label: "Dark" }]} /></Line>
      <Line name="Colors" words="theme palette clay moss harbor plum rose honey slate midnight" tall>
        <div class="swatches" role="radiogroup" aria-label="Colors">
          {COLORS.map((c) => (
            <button type="button" role="radio" aria-checked={l.color === c.id} class={`swatch${l.color === c.id ? " on" : ""}`} data-color={c.id} onClick={() => set({ color: c.id })}>
              <span class="chip"><i class="a" /><i class="b" /><i class="c" /></span>{c.name}
            </button>
          ))}
        </div>
      </Line>
      <Line name="Color of buttons" text="Your own instead of the one that comes with the colors." words="accent highlight custom" tall>
        <div class="accents">
          <button type="button" class={`dot none-own${l.accent ? "" : " on"}`} aria-pressed={!l.accent} title="The usual one" aria-label="The usual one" onClick={() => set({ accent: null })}><Icon name="x" size={14} /></button>
          {ACCENTS.map((a) => <button type="button" class={`dot${l.accent === a ? " on" : ""}`} aria-pressed={l.accent === a} aria-label={`Color ${a}`} style={{ background: a }} onClick={() => set({ accent: a })} />)}
          <label class={`dot any${l.accent && !ACCENTS.includes(l.accent) ? " on" : ""}`} title="Any color" style={l.accent && !ACCENTS.includes(l.accent) ? { background: l.accent } : undefined}><Icon name="plus" size={14} /><input type="color" aria-label="Any color" value={l.accent ?? "#a94e2c"} onChange={(e) => set({ accent: e.currentTarget.value })} /></label>
        </div>
      </Line>
      <Line name="Letters of the answers" text="Everything else keeps the plain ones." words="font serif sans"><Choice label="Letters of the answers" value={l.letters} onChange={(letters) => set({ letters })} options={[{ value: "serif", label: "Like a book" }, { value: "sans", label: "Plain" }]} /></Line>
      <Line name="Size" text="Also with Ctrl and plus or minus." words="zoom bigger smaller text"><Pick name="Size" value={l.size} set={(size) => set({ size })} options={[...new Set([80, 90, 100, 110, 120, 135, 150, l.size])].sort((a, b) => a - b).map((n) => ({ value: n, label: `${n}%` }))} /></Line>
      <Line name="Movement" text={{ full: "The lamp swings, and things slide into place.", calm: "Things only fade in and out.", off: "Nothing moves." }[l.motion]} words="animation motion"><Choice label="Movement" value={l.motion} onChange={(motion: Motion) => set({ motion })} options={[{ value: "full", label: "All of it" }, { value: "calm", label: "Calm" }, { value: "off", label: "None" }]} /></Line>
      <Toggle name="Hanging lamp" text="It is on while a model is loaded, and breathes while one works." words="light cord" on={l.lamp} set={(lamp) => set({ lamp })} />
      <Toggle name="Show how quick an answer was" text="Below each one, with the model that gave it." words="speed tokens words per second" on={l.speed} set={(speed) => set({ speed })} />
    </>
  );
}

function Shortcuts({ s }: { s: Settings }) {
  const [open, setOpen] = useState<{ at: number; v: Shortcut } | null>(null);
  const all = s.shortcuts;
  const save = async (v: Shortcut, at: number) => {
    const name = v.name.trim().toLowerCase().replace(/^\/+/, "").replace(/\s+/g, "-");
    if (all.some((x, i) => i !== at && x.name === name)) return toast(`There already is one called /${name}.`, true);
    const next = { name, text: v.text };
    await saveSettings({ shortcuts: at < 0 ? [...all, next] : all.map((x, i) => (i === at ? next : x)) });
    setOpen(null);
  };
  return (
    <Line name="Shortcuts" text="Type a slash in the message box to use one." words={`slash prompts templates ${all.map((x) => x.name).join(" ")}`} tall>
      <div class="chips">
        {all.map((x, i) => <span class="chip-row"><button type="button" class="btn small" onClick={() => setOpen({ at: i, v: x })}>/{x.name}</button><IconButton icon="x" size={13} label={`Delete /${x.name}`} onClick={() => void saveSettings({ shortcuts: all.filter((_, n) => n !== i) })} /></span>)}
        <Button small icon="plus" onClick={() => setOpen({ at: -1, v: { name: "", text: "" } })}>Add</Button>
      </div>
      {open && (
        <Dialog title={open.at < 0 ? "New shortcut" : `Change /${open.v.name}`} onClose={() => setOpen(null)}>
          <form class="form" onSubmit={(e) => { e.preventDefault(); void save(open.v, open.at); }}>
            <label>Name<input value={open.v.name} maxLength={24} required placeholder="summarize" onInput={(e) => setOpen({ ...open, v: { ...open.v, name: e.currentTarget.value } })} /></label>
            <label>What it writes for you<textarea rows={6} required value={open.v.text} placeholder="Summarize this in three short points:" onInput={(e) => setOpen({ ...open, v: { ...open.v, text: e.currentTarget.value } })} /></label>
            <div class="acts"><Button kind="primary" type="submit" disabled={!open.v.name.trim() || !open.v.text.trim()}>Save</Button></div>
          </form>
        </Dialog>
      )}
    </Line>
  );
}

function Memories({ s }: { s: Settings }) {
  const o = overview.value!;
  const [fact, setFact] = useState("");
  const add = async (e: Event) => {
    e.preventDefault();
    if (fact.trim() && (await act("remember", { text: fact })) !== undefined) { setFact(""); await refresh(); }
  };
  const edit = async (id: string, text: string | null) => { await act("edit_memory", { id, text }); await refresh(); };
  const folder = async (directory: boolean) => {
    const p = (await open({ directory, multiple: true, title: directory ? "Choose folders" : "Choose files" })) as string[] | null;
    if (p) await saveSettings({ shelf: [...new Set([...s.shelf, ...p])] });
  };
  return (
    <>
      <Toggle name="Remember things about me" text="The chat keeps what you tell it about yourself for later chats. It stays on this PC, and you can change or delete each line here." words="memory facts" on={s.memory} set={(memory) => void saveSettings({ memory })} />
      <Line name="What it knows" words={o.memories.map((m) => m.text).join(" ")} text={o.memories.length ? undefined : "Nothing yet. Tell it in a chat, such as \"remember that I study chemistry\", or add something here."} tall>
        {o.memories.length > 0 && <ul class="facts-list">{o.memories.map((m) => <li key={m.id}><Field label="What it knows" value={m.text} onSave={(t) => void edit(m.id, t.trim() || null)} /><IconButton icon="trash" size={15} label="Forget this" onClick={() => void edit(m.id, null)} /></li>)}</ul>}
        <form class="add-fact" onSubmit={(e) => void add(e)}><input aria-label="Something to remember" placeholder="I like short answers" maxLength={300} value={fact} onInput={(e) => setFact(e.currentTarget.value)} /><Button small type="submit" disabled={!fact.trim()}>Add</Button>{o.memories.length > 1 && <Button small kind="quiet" onClick={() => confirm("Forget everything?", "All lines are deleted. Your chats stay.", "Forget all", async () => { await act("clear_memory"); await refresh(); })}>Forget all</Button>}</form>
      </Line>
      <Line name="Your notes" words={`files folders documents pdf word search look up ${s.shelf.join(" ")}`} text="Folders and files the chat may search when you ask about them. It reads text, PDF, Word, PowerPoint, Excel and e-books, and only on this PC." tall>
        {s.shelf.length > 0 && <ul class="facts-list">{s.shelf.map((p) => <li key={p}><Icon name="folder" size={16} /><span class="selectable" title={p}><b>{base(p)}</b> <small>{p}</small></span><IconButton icon="x" size={14} label={`Stop using ${base(p)}`} onClick={() => void saveSettings({ shelf: s.shelf.filter((x) => x !== p) })} /></li>)}</ul>}
        <div class="acts"><Button small icon="folder" onClick={() => void folder(true)}>Add a folder</Button><Button small icon="file" onClick={() => void folder(false)}>Add files</Button></div>
      </Line>
    </>
  );
}

export function SettingsPage() {
  const o = overview.value!;
  const s = o.settings;
  const [log, setLog] = useState<string | null>(null);
  const [looking, setLooking] = useState(false);
  const [q, setQ] = useState("");
  const find = useRef<HTMLInputElement>(null);
  const page = useRef<HTMLDivElement>(null);
  const ask = q.trim();
  const at = section.value;
  const nav = useSlide<HTMLElement>(`${at}${!!ask}`);
  useEffect(() => { page.current?.scrollTo(0, 0); }, [at]);
  useEffect(() => {
    const f = (e: KeyboardEvent) => { if ((e.ctrlKey || e.metaKey) && e.key === "f") { e.preventDefault(); find.current?.focus(); } };
    addEventListener("keydown", f);
    return () => removeEventListener("keydown", f);
  }, []);
  const folder = async (key: "modelsDir" | "projectsDir") => {
    const p = (await open({ directory: true, defaultPath: s[key] })) as string | null;
    if (p) await saveSettings({ [key]: p });
  };
  const check = async () => {
    setLooking(true);
    const u = await act<Update | null>("check_update");
    setLooking(false);
    if (u === undefined) return;
    update.value = u;
    if (!u) toast("You have the newest version.");
  };
  const u = update.value;
  const texts = o.models.filter((m) => m.installed && m.roles.some((r) => r === "chat" || r === "code"));
  // Lumus lists the main card first. Here they keep one order, or the menu would shuffle.
  const cards = o.hardware.gpus.filter((g) => g.vramMb >= 2048).sort((a, b) => b.vramMb - a.vramMb || a.id.localeCompare(b.id));
  const main = o.hardware.gpus[0];
  const helpers = o.models.filter((m) => m.installed);
  const helps = (id: string) => !s.teamHelpers.length || s.teamHelpers.includes(id);
  const live = (l: Partial<Live>) => void saveSettings({ live: { ...s.live, ...l } });
  const setHelper = (id: string, on: boolean) => {
    const now = helpers.filter((m) => (m.id === id ? on : helps(m.id))).map((m) => m.id);
    if (!now.length) return toast("The lead needs at least one helper.", true);
    void saveSettings({ teamHelpers: now.length === helpers.length ? [] : now });
  };
  const sizes = (v: Partial<Settings["sizes"]>) => void saveSettings({ sizes: { ...s.sizes, ...v } });
  const models = (first: string) => [{ value: "", label: first }, ...texts.map((m) => ({ value: m.id, label: m.name }))];
  const prompt = (name: string, text: string, own: string, original: string, save: (v: string) => void) => (
    <Line name={name} text={text} words="system prompt" tall>
      <Field area rows={8} label={name} value={own || original} onSave={save} />
      {own && <div class="acts"><Button small onClick={() => confirm("Put the original back?", "Your version will be lost.", "Put back original", () => save(""))}>Put back original</Button></div>}
    </Line>
  );
  const parts: Record<Section, () => ComponentChildren> = {
    look: () => <Looks s={s} />,
    chat: () => <>
      <Line name="Your instructions" text="Added to every chat. For example, how you like answers or which language to code in." words="custom" tall><Field area label="Your instructions" value={s.instructions} onSave={(instructions) => void saveSettings({ instructions })} /></Line>
      <Shortcuts s={s} />
      <Line name="Enter" text={s.enterSends ? "Shift+Enter starts a new line." : "Ctrl+Enter sends."} words="key send keyboard"><Choice label="Enter" value={s.enterSends ? "send" : "line"} onChange={(v) => void saveSettings({ enterSends: v === "send" })} options={[{ value: "send", label: "Sends" }, { value: "line", label: "New line" }]} /></Line>
      <Line name="When Lumus opens" words="start last chat"><Choice label="When Lumus opens" value={s.lastChat ? "last" : "new"} onChange={(v) => void saveSettings({ lastChat: v === "last" })} options={[{ value: "last", label: "Show my last chat" }, { value: "new", label: "Start a new one" }]} /></Line>
      <Toggle name="Read every answer aloud" text="As soon as it is done. You can also press the speaker below an answer." words="speech voice" on={s.readAnswers} set={(readAnswers) => void saveSettings({ readAnswers })} />
      <Line name="Voice" text="Used by the voice that runs on this PC. ElevenLabs and Fish Audio have their own, in Connectors."><Pick name="Voice" value={s.voice} set={(voice) => void saveSettings({ voice })} options={Array.from({ length: 10 }, (_, i) => ({ value: i, label: i < 5 ? `Woman ${i + 1}` : `Man ${i - 4}` }))} /></Line>
      <Toggle name="Blink in the taskbar" text="When an answer is done while you do something else." words="notify notification" on={s.blink} set={(blink) => void saveSettings({ blink })} />
      <Toggle name="Ask me questions" text="A model may ask you something when it needs to know, and interview you when you want it to. Smaller models are not always good at this." on={s.askMe} set={(askMe) => void saveSettings({ askMe })} />
      {prompt("What the chat model is told", "Before every conversation.", s.chatPrompt, o.chatPrompt, (chatPrompt) => void saveSettings({ chatPrompt }))}
      {prompt("What the coding model is told", "Take care: it relies on this to use its tools.", s.codePrompt, o.codePrompt, (codePrompt) => void saveSettings({ codePrompt }))}
    </>,
    speed: () => <>
      <Toggle name="Small model for easy questions" text={!s.sizes.on ? "Off. The chat model answers everything." : o.pair ? `${o.pair.quick} answers what is easy, and ${o.pair.strong} what is hard.${cards.length > 1 ? " With two cards, each keeps its own." : ""}` : "On, but it needs two chat models of different sizes. Get a small one on the Models page."} words="quick strong big pair router sizes" on={s.sizes.on} set={(on) => sizes({ on })} />
      {s.sizes.on && texts.length > 1 && <Line name="Which two" text="Leave it to Lumus, or choose yourself." words="small big quick strong"><Pick name="Small model" value={s.sizes.quick ?? ""} set={(v) => sizes({ quick: v || null })} options={models("Small: automatic")} /><Pick name="Big model" value={s.sizes.strong ?? ""} set={(v) => sizes({ strong: v || null })} options={models("Big: automatic")} /></Line>}
      <Toggle name="Guess words ahead" text="Models that can do it write several words at once and check them. The answer stays the same, only quicker." words="speculative mtp draft faster" on={s.writeAhead} set={(writeAhead) => void saveSettings({ writeAhead })} />
      <Toggle name="Get ready while I type" text="Loads the model and reads the chat before you press send." words="warm preload faster" on={s.getReady} set={(getReady) => void saveSettings({ getReady })} />
      <Toggle name="Fit more into the graphics memory" text="Keeps chats in half the space, with a little less precision. Helps when a model only just fits." words="kv cache quantized vram" on={s.smallMemory} set={(smallMemory) => void saveSettings({ smallMemory })} />
      <Toggle name="Keep models in memory" text={s.keepReady ? (o.ready.length ? `Switching to these does not wait for the disk: ${o.ready.join(", ")}.` : `Reads your models into spare memory when Lumus opens, so switching does not wait for the disk. This PC has ${gb(o.hardware.ramMb)}.`) : "Models are read from the disk each time you switch."} words="ram preload launch switch" on={s.keepReady} set={(keepReady) => void saveSettings({ keepReady })} />
      {s.keepReady && <Line name="Largest model to keep there" text="The ones you use come first, then the smallest. It stops before the memory gets tight." words="ram gigabyte limit"><Pick name="Largest model to keep there" value={s.readyGb} set={(readyGb) => void saveSettings({ readyGb })} options={[...new Set([0, 2, 4, 8, 12, 16, 24, 32, 64, s.readyGb])].sort((a, b) => a - b).map((n) => ({ value: n, label: n ? `${n} GB` : "Only the ones I use" }))} /></Line>}
      <Line name="Free memory after" text="Unloads the model when you have not used it for a while." words="idle unload"><Pick name="Free memory after" value={s.idleMinutes} set={(idleMinutes) => void saveSettings({ idleMinutes })} options={[...[...new Set([5, 15, 30, 60, 180, s.idleMinutes])].filter(Boolean).sort((a, b) => a - b).map((n) => ({ value: n, label: n < 60 ? `${n} minutes` : n === 60 ? "1 hour" : `${n / 60} hours` })), { value: 0, label: "Never" }]} /></Line>
      {cards.length > 1 && <>
        <Line name="Main graphics card" text="Used first. Chat runs here." words="gpu"><select class="card" aria-label="Main graphics card" value={main.id} onChange={(e) => void saveSettings({ mainCard: e.currentTarget.value })}>{cards.map((g) => <option value={g.id}>{g.name}{cards.some((x) => x !== g && x.name === g.name) ? ` (${cards.filter((x) => x.name === g.name).indexOf(g) + 1})` : ""}, {Math.round(g.vramMb / 1024)} GB</option>)}</select></Line>
        <Line name="Use your cards" words="gpu multi" text={{
          apart: "Each card runs its own model, so chat, code and pictures can work at the same time without unloading each other. A model too big for one card uses both.",
          share: "One big model at a time, and the small one beside it when there is room. One that fits on a single card runs there, as that is faster. Pictures use the main card.",
          one: "Everything runs on the main card. The others stay free for games and other programs.",
        }[s.cards]}><Choice label="Use your cards" value={s.cards} onChange={(cards) => void saveSettings({ cards })} options={[{ value: "apart", label: "Both, multitask" }, { value: "share", label: "Both, one model" }, { value: "one", label: "Main only" }]} /></Line>
        {s.cards !== "one" && s.backend === "cuda" && cards.some((g) => g.vendor !== "nvidia") && <div class="err">CUDA only sees NVIDIA cards. Pick Vulkan below to use both.</div>}
        {s.cards !== "one" && s.backend === "cpu" && <div class="err">Your cards are not used while models run with CPU only. Pick Automatic below.</div>}
      </>}
      <Line name="Chat memory" text="How much of a chat and its files the model can keep in mind. More uses more graphics memory." words="context tokens"><Ctx label="Chat memory" value={s.context} onChange={(context) => void saveSettings({ context })} /></Line>
      <Line name="Claude Code memory" text="Claude Code needs at least 32,768." words="context tokens"><Ctx label="Claude Code memory" value={s.claudeContext} onChange={(claudeContext) => void saveSettings({ claudeContext })} /></Line>
      <Line name="Run models with" words="engine vulkan cuda cpu backend" text={o.engines.length ? `Installed: ${o.engines.map((e) => `${e.engine} engine ${e.tag}, ${e.backend}`).join("; ")}` : "Engines download with your first model."}><Pick name="Run models with" value={s.backend} set={(backend) => void saveSettings({ backend })} options={(Object.keys(ENGINE) as Backend[]).map((b) => ({ value: b, label: ENGINE[b] }))} /></Line>
      <Line name="Update the engines" text="Newer engines run newer models, and are often quicker."><Button small onClick={async () => { for (const e of o.engines) await act("download_engine", { engine: e.engine }); toast("Updating the engines. Progress is on the Models page."); }}>Update engines</Button></Line>
    </>,
    memory: () => <Memories s={s} />,
    rights: () => <>
      <Line name="Before it changes a file" text="Commands have a switch of their own below."><Choice label="Before it changes a file" value={s.editMode} onChange={(editMode) => void saveSettings({ editMode })} options={[{ value: "ask", label: "Ask me first" }, { value: "auto", label: "Save right away" }]} /></Line>
      {CAN.map((c) => <Toggle name={c.name} text={c.text || undefined} on={s.can[c.key]} set={(on) => void saveSettings({ can: { ...s.can, [c.key]: on } })} />)}
      {FREE.map((f) => <Toggle name={f.name} text={f.text} on={s.free.all || s.free[f.key]} disabled={s.free.all} set={(on) => void saveSettings({ free: { ...s.free, [f.key]: on }, ...(f.key === "prompt" && on ? { can: { ...s.can, changePrompt: true } } : {}) })} />)}
      <Toggle name="Do everything without asking" words="yolo free" text={s.free.all ? <span class="warn">On. Nothing is asked before files change, commands run, websites open, files download or something is sent through a connector.</span> : "No questions at all. What is switched off above stays off."}
        on={s.free.all} set={(all) => all ? confirm("Do everything without asking?", "Lumus will change files, run commands, download files and send things through your connectors without a question. A model can make mistakes, and a website can try to trick it into harmful steps. Keep a backup of what matters.", "Turn on", () => void saveSettings({ free: { ...s.free, all } })) : void saveSettings({ free: { ...s.free, all } })} />
      <Toggle name="Whole PC" words="files anywhere" text={s.wholePc ? "On. Live mode can use files anywhere, and coding chats can read them. Places with passwords and keys, and Windows itself, stay closed." : "Off. Live mode only sees your projects folder, and a chat only its own."}
        on={s.wholePc} set={(wholePc) => wholePc ? confirm("Open the whole PC?", "Lumus can then find and read your files, and open them. It still asks before it moves, replaces or deletes one, and deleted files go to the Recycle Bin. Folders with passwords, keys and app data stay closed.", "Open", () => void saveSettings({ wholePc })) : void saveSettings({ wholePc })} />
    </>,
    sound: () => <Audio s={s} Line={Line} />,
    live: () => <>
      <Line name="Live mode" words="voice talk microphone" text={s.live.on ? "On. Press Ctrl+Alt+L and speak. Esc or the word \"stop\" ends what it is doing. It works while Lumus is open or minimized." : "Talk with Lumus and let it use this PC: open apps and websites, click, type and find files. It is new, so watch what it does."}>
        {s.live.on && <Button small icon="mic" onClick={() => void act("live_open")}>Start</Button>}
        <Switch label="Live mode" on={s.live.on} onChange={(on) => on ? void needMic(() => live({ on })) : live({ on: false, wake: false })} />
      </Line>
      <Toggle name={'Listen for "Hey Lumus"'} text="Keeps the microphone on while Lumus is open. What it hears is written down on this PC to check for the name, and is not kept." on={s.live.wake} disabled={!s.live.on} set={(wake) => live({ wake })} />
      <Line name="It does not hear you?" text="Let Lumus find the right microphone, or pick one yourself." words="microphone speaker input output"><Button small onClick={() => goTo("sound")}>Open sound settings</Button></Line>
      <Line name="Live model" text="A small one answers sooner. A bigger one makes fewer mistakes."><Pick name="Live model" value={s.live.model ?? ""} set={(v) => live({ model: v || null })} options={models("Same as chat")} /></Line>
      <Line name="What it asks first" text="Sending, posting, deleting, moving, replacing and signing out need your yes. Buying, installing and running commands need a click. It never types passwords or card numbers, and never uses a terminal, the registry or your password manager. The switches for doing things without asking do not change this." />
    </>,
    team: () => <>
      <Toggle name="Use a team for big jobs" text="One model plans the work, gives each part to the model that suits it, checks the results and asks for repairs. Parts that do not need each other run at the same time. You can always start one yourself by picking Team under the message box." on={s.team} set={(team) => void saveSettings({ team })} />
      <Line name="Lead model" text="Pick your strongest one. It does the planning and checking."><Pick name="Lead model" value={s.teamLead ?? ""} set={(v) => void saveSettings({ teamLead: v || null })} options={models("Same as chat")} /></Line>
      {helpers.length > 0 && <Line name="Helpers" text="Models the lead may give work to." words={helpers.map((h) => h.name).join(" ")} tall><div class="helpers">{helpers.map((m) => <label><input type="checkbox" checked={helps(m.id)} onChange={(e) => { setHelper(m.id, e.currentTarget.checked); e.currentTarget.checked = helps(m.id); }} />{m.name}</label>)}</div></Line>}
      {texts.length > 1 && <Line name="Compare" text="Pick Compare under the message box to ask up to four models the same thing. Tick the ones you want, or none for Lumus to choose." words={`side by side ${texts.map((h) => h.name).join(" ")}`} tall><div class="helpers">{texts.map((m) => <label><input type="checkbox" checked={s.compare.includes(m.id)} disabled={!s.compare.includes(m.id) && s.compare.length >= 4} onChange={(e) => void saveSettings({ compare: e.currentTarget.checked ? [...s.compare, m.id] : s.compare.filter((x) => x !== m.id) })} />{m.name}</label>)}</div></Line>}
    </>,
    programs: () => <>
      <Line name="Other programs" text="Anything that works with the OpenAI or Anthropic API can use your models at this address. That covers chat, code, pictures, reading aloud, dictation and embeddings." words="api openai anthropic address key server" tall>
        <dl class="addr">
          <dt>OpenAI address</dt><dd class="selectable">http://127.0.0.1:{s.gatewayPort}/v1</dd>
          <dt>Anthropic address</dt><dd class="selectable">http://127.0.0.1:{s.gatewayPort}</dd>
          <dt>Models</dt><dd class="selectable">{["lumus-code", "lumus-chat", ...s.ownModels.map((m) => m.id)].join(", ")}</dd>
          <dt>Key</dt><dd><Button small icon="copy" onClick={() => void copy(settings.value!.gatewayToken, "Key copied.")}>Copy key</Button></dd>
        </dl>
      </Line>
      <Line name="Local port" text="For Claude Code and other programs. If another program uses it, Lumus takes the next free one."><Field type="number" label="Local port" min={1024} max={65535} value={String(s.gatewayPort)} onSave={(v) => void saveSettings({ gatewayPort: Math.min(65535, Math.max(1024, Number(v) || 4517)) })} /></Line>
      <Line name="Private key" text="Make a new one if you shared it by accident. Claude Code gets the new key by itself; other programs need it from you."><Button small onClick={() => confirm("Make a new key?", "Other programs stop working until you give them the new key. Claude Code only needs a restart.", "Make new key", async () => { await act("new_key"); await refresh(); })}>New key</Button></Line>
      <Toggle name="Programs made for Ollama" text={o.ollamaError && s.ollama ? undefined : s.ollama ? "On. They find your models at http://127.0.0.1:11434, where Ollama would be. Any program on this PC can use it without a key. Websites cannot." : "Lumus answers in place of Ollama, so programs that only know Ollama work with your models. Close Ollama first if you have it."} on={s.ollama} set={(ollama) => void saveSettings({ ollama })} />
      {s.ollama && o.ollamaError && <div class="err">{o.ollamaError}</div>}
      <Toggle name="Let other devices in" words="network lan" text={s.network ? <>On. Devices in your network reach your models at <span class="selectable">http://{o.networkAddress ?? "the address of this PC"}:{s.gatewayPort}/v1</span> with your key. What they send is not encrypted, so only use this at home. Your phone does not need this: connect it in Connectors.</> : "Computers in your home network can use your models with your key. Windows asks once if you allow it. Your phone does not need this: connect it in Connectors."} on={s.network} set={(network) => void saveSettings({ network })} />
    </>,
    files: () => <>
      <Line name="Models are kept in" text={<span class="selectable">{s.modelsDir}</span>} words="folder disk"><Button small onClick={() => confirm("Change the models folder?", "Models you already have stay in the old folder. Move them to the new one yourself to keep using them.", "Choose folder", () => void folder("modelsDir"))}>Change</Button></Line>
      <Line name="New projects go in" text={<span class="selectable">{s.projectsDir}</span>} words="folder"><Button small onClick={() => void folder("projectsDir")}>Change</Button></Line>
      <Line name="Everything else" text="Chats, pictures and settings." words="data folder"><Button small onClick={() => void act("show_path", { path: o.dataDir })}>Open data folder</Button></Line>
      <Line name="Hugging Face token" text="Only for models that make you accept terms first. Stored on this PC."><Field type="password" label="Hugging Face token" value={s.hfToken} placeholder="hf_..." onSave={(hfToken) => void saveSettings({ hfToken })} /></Line>
      <Toggle name="Look for new models" text="Opening the Models page asks Hugging Face what is new, at most every three days. Your chat model picks the ones worth a look." on={s.findModels} set={(findModels) => void saveSettings({ findModels })} />
    </>,
    about: () => <>
      <Line name={`Lumus ${o.version}`} words="version update" text={u ? (updateReady.value ? `Version ${u.version} is downloaded. It installs when you close Lumus.` : `Version ${u.version} is available.`) : undefined}>
        {u ? <Button small kind="primary" onClick={() => (u.automatic ? void act("install_update") : void act("open_link", { url: u.url }))}>{u.automatic ? "Restart and update" : "Open download page"}</Button> : <Button small disabled={looking} onClick={() => void check()}>{looking ? "Checking" : "Check for updates"}</Button>}
      </Line>
      {u?.notes && !ask && <pre class="notes selectable">{u.notes}</pre>}
      <Toggle name="Update automatically" text="New versions download in the background and install when you close Lumus." on={s.checkUpdates} set={(checkUpdates) => void saveSettings({ checkUpdates })} />
      <Line name="Privacy" text="No account and no tracking. Chats, pictures and files stay on this PC. Lumus goes online to download models and engines, search Hugging Face and check for updates, and to the services and connectors you turn on yourself." />
      <Line name="This PC" words="hardware graphics card processor memory" text={[o.hardware.cpu, `${gb(o.hardware.ramMb)} of memory`, ...o.hardware.gpus.map((g) => `${g.name}, ${gb(g.vramMb)}`)].filter(Boolean).join("; ")} />
      <Line name="Something wrong?" text="The log shows what happened. It can contain file names and folder paths." words="log problem report bug"><Button small onClick={async () => setLog(await call<string>("recent_log"))}>View log</Button><Button small onClick={() => void act("open_link", { url: "https://github.com/FerraroGage/lumus/issues" })}>Report a problem</Button></Line>
      <Line name="Set up again" text="Pick models from the start. Nothing is deleted."><Button small onClick={() => void saveSettings({ setupDone: false })}>Open setup</Button></Line>
    </>,
  };
  const shown = ask ? SECTIONS : SECTIONS.filter((x) => x.id === at);
  return (
    <div class="settings-page">
      <aside class="settings-nav">
        <h1>Settings</h1>
        <label class="find"><Icon name="search" size={15} /><input ref={find} placeholder="Search settings" value={q} onInput={(e) => setQ(e.currentTarget.value)} onKeyDown={(e) => e.key === "Escape" && setQ("")} /></label>
        <nav ref={nav} class="nav slide" aria-label="Parts of the settings">
          {SECTIONS.map((x) => <button type="button" class={!ask && x.id === at ? "on" : ""} aria-current={!ask && x.id === at ? "page" : undefined} onClick={() => { setQ(""); section.value = x.id; }}><Icon name={x.icon} size={17} />{x.name}</button>)}
        </nav>
      </aside>
      <div ref={page} class="page settings" key={ask ? "find" : at}>
        <Ask.Provider value={ask}>
          {shown.map((x) => <section key={x.id}><h2>{x.name}</h2>{parts[x.id]()}</section>)}
          {ask && <p class="none nothing">No setting has these words.</p>}
        </Ask.Provider>
      </div>
      {log !== null && <Dialog title="Log" wide onClose={() => setLog(null)}><pre class="log selectable">{log || "The log is empty."}</pre><footer><Button icon="copy" onClick={() => void copy(log)}>Copy</Button></footer></Dialog>}
    </div>
  );
}
