import type { ComponentChildren } from "preact";
import { useState } from "preact/hooks";
import { open } from "@tauri-apps/plugin-dialog";
import { act, call, overview, refresh, saveSettings, toast, update, updateReady } from "./state";
import { Button, Choice, confirm, copy, Dialog, Field, Switch } from "./ui";
import { needMic } from "./listen";
import type { Backend, Can, Live, Update } from "./types";

const Line = ({ name, text, children }: { name: string; text?: ComponentChildren; children: ComponentChildren }) => (
  <div class="line"><div><b>{name}</b>{text && <p>{text}</p>}</div><div class="line-act">{children}</div></div>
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
  { key: "prompt", name: "Change its system prompt without asking", text: "When you tell it in a chat how to behave. You can go back to the original below." },
];
const CTX = [8192, 16384, 32768, 65536, 131072];
const Ctx = ({ value, onChange, label }: { value: number; onChange: (n: number) => void; label: string }) => (
  <select aria-label={label} value={value} onChange={(e) => onChange(Number(e.currentTarget.value))}>
    {[...new Set([...CTX, value])].sort((a, b) => a - b).map((n) => <option value={n}>{n.toLocaleString("en-US")} tokens</option>)}
  </select>
);
const ENGINE: Record<Backend, string> = { auto: "Automatic", vulkan: "Vulkan (any graphics card)", cuda: "CUDA (NVIDIA only)", cpu: "CPU only" };

export function SettingsPage() {
  const o = overview.value!;
  const s = o.settings;
  const [log, setLog] = useState<string | null>(null);
  const [looking, setLooking] = useState(false);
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
  const prompt = (name: string, text: string, own: string, original: string, save: (v: string) => void) => (
    <div class="line tall">
      <div class="line-top"><div><b>{name}</b><p>{text}</p></div>{own && <Button small onClick={() => confirm("Put the original back?", "Your version will be lost.", "Put back original", () => save(""))}>Put back original</Button>}</div>
      <Field area rows={8} label={name} value={own || original} onSave={save} />
    </div>
  );
  return (
    <div class="page settings">
      <header class="page-head"><h1>Settings</h1></header>
      <section>
        <h2>General</h2>
        <Line name="Look"><Choice label="Look" value={s.theme} onChange={(theme) => void saveSettings({ theme })} options={[{ value: "system", label: "Same as Windows" }, { value: "light", label: "Light" }, { value: "dark", label: "Dark" }]} /></Line>
        <Line name="Changing files" text="Commands have a switch of their own below."><Choice label="Changing files" value={s.editMode} onChange={(editMode) => void saveSettings({ editMode })} options={[{ value: "ask", label: "Ask me first" }, { value: "auto", label: "Save right away" }]} /></Line>
        <Line name="Voice" text="Used when you ask to hear something."><select aria-label="Voice" value={s.voice} onChange={(e) => void saveSettings({ voice: Number(e.currentTarget.value) })}>{Array.from({ length: 10 }, (_, i) => <option value={i}>{i < 5 ? `Woman ${i + 1}` : `Man ${i - 4}`}</option>)}</select></Line>
        <Line name="New projects go in" text={<span class="selectable">{s.projectsDir}</span>}><Button small onClick={() => void folder("projectsDir")}>Change</Button></Line>
        <div class="line tall"><div><b>Your instructions</b><p>Added to every chat. For example, how you like answers or which language to code in.</p></div><Field area label="Your instructions" value={s.instructions} onSave={(instructions) => void saveSettings({ instructions })} /></div>
      </section>
      <section>
        <h2>What the AI can do</h2>
        {CAN.map((c) => <Line name={c.name} text={c.text || undefined}><Switch label={c.name} on={s.can[c.key]} onChange={(on) => void saveSettings({ can: { ...s.can, [c.key]: on } })} /></Line>)}
        <Line name="Ask me questions" text="A model may ask you something when it needs to know, and interview you when you want it to. Smaller models are not always good at this."><Switch label="Ask me questions" on={s.askMe} onChange={(askMe) => void saveSettings({ askMe })} /></Line>
      </section>
      <section>
        <h2>Without asking</h2>
        {FREE.map((f) => <Line name={f.name} text={f.text}><Switch label={f.name} on={s.free.all || s.free[f.key]} disabled={s.free.all} onChange={(on) => void saveSettings({ free: { ...s.free, [f.key]: on }, ...(f.key === "prompt" && on ? { can: { ...s.can, changePrompt: true } } : {}) })} /></Line>)}
        <Line name="Do everything without asking" text={s.free.all ? <span class="warn">On. Nothing is asked before files change, commands run, websites open, files download or something is sent through a connector.</span> : "No questions at all. What is switched off above stays off."}>
          <Switch label="Do everything without asking" on={s.free.all} onChange={(all) => all ? confirm("Do everything without asking?", "Lumus will change files, run commands, download files and send things through your connectors without a question. A model can make mistakes, and a website can try to trick it into harmful steps. Keep a backup of what matters.", "Turn on", () => void saveSettings({ free: { ...s.free, all } })) : void saveSettings({ free: { ...s.free, all } })} />
        </Line>
      </section>
      <section>
        <h2>Live</h2>
        <Line name="Live mode" text={s.live.on ? "On. Press Ctrl+Alt+L and speak. Esc or the word \"stop\" ends what it is doing. It works while Lumus is open or minimized." : "Talk with Lumus and let it use this PC: open apps and websites, click, type and find files. It is new, so watch what it does."}>
          {s.live.on && <Button small icon="mic" onClick={() => void act("live_open")}>Start</Button>}
          <Switch label="Live mode" on={s.live.on} onChange={(on) => on ? void needMic(() => live({ on })) : live({ on: false, wake: false })} />
        </Line>
        <Line name={'Listen for "Hey Lumus"'} text="Keeps the microphone on while Lumus is open. What it hears is written down on this PC to check for the name, and is not kept."><Switch label="Listen for Hey Lumus" on={s.live.wake} disabled={!s.live.on} onChange={(wake) => live({ wake })} /></Line>
        <Line name="Live model" text="A small one answers sooner. A bigger one makes fewer mistakes."><select aria-label="Live model" value={s.live.model ?? ""} onChange={(e) => live({ model: e.currentTarget.value || null })}><option value="">Same as chat</option>{texts.map((m) => <option value={m.id}>{m.name}</option>)}</select></Line>
        <Line name="Whole PC" text={s.wholePc ? "On. Live mode can use files anywhere, and coding chats can read them. Places with passwords and keys, and Windows itself, stay closed." : "Off. Live mode only sees your projects folder, and a chat only its own."}>
          <Switch label="Whole PC" on={s.wholePc} onChange={(wholePc) => wholePc ? confirm("Open the whole PC?", "Lumus can then find and read your files, and open them. It still asks before it moves, replaces or deletes one, and deleted files go to the Recycle Bin. Folders with passwords, keys and app data stay closed.", "Open", () => void saveSettings({ wholePc })) : void saveSettings({ wholePc })} />
        </Line>
        <Line name="What it asks first" text="Sending, posting, deleting, moving, replacing and signing out need your yes. Buying, installing and running commands need a click. It never types passwords or card numbers, and never uses a terminal, the registry or your password manager. The switches under Without asking do not change this."><span /></Line>
      </section>
      <section>
        <h2>System prompts</h2>
        {prompt("Chat", "What the chat model is told before every conversation.", s.chatPrompt, o.chatPrompt, (chatPrompt) => void saveSettings({ chatPrompt }))}
        {prompt("Coding", "What the coding model is told. Take care: it relies on this to use its tools.", s.codePrompt, o.codePrompt, (codePrompt) => void saveSettings({ codePrompt }))}
      </section>
      <section>
        <h2>Team</h2>
        <Line name="Use a team for big jobs" text="One model plans the work, gives each part to the model that suits it, checks the results and asks for repairs. Slower than a single model. You can always start one yourself by picking Team under the message box."><Switch label="Use a team for big jobs" on={s.team} onChange={(team) => void saveSettings({ team })} /></Line>
        <Line name="Lead model" text="Pick your strongest one. It does the planning and checking."><select aria-label="Lead model" value={s.teamLead ?? ""} onChange={(e) => void saveSettings({ teamLead: e.currentTarget.value || null })}><option value="">Same as chat</option>{texts.map((m) => <option value={m.id}>{m.name}</option>)}</select></Line>
        {helpers.length > 0 && <div class="line tall"><div><b>Helpers</b><p>Models the lead may give work to.</p></div><div class="helpers">{helpers.map((m) => <label><input type="checkbox" checked={helps(m.id)} onChange={(e) => { setHelper(m.id, e.currentTarget.checked); e.currentTarget.checked = helps(m.id); }} />{m.name}</label>)}</div></div>}
      </section>
      <section>
        <h2>Performance</h2>
        {cards.length > 1 && <>
          <Line name="Main graphics card" text="Used first. Chat runs here."><select class="card" aria-label="Main graphics card" value={main.id} onChange={(e) => void saveSettings({ mainCard: e.currentTarget.value })}>{cards.map((g) => <option value={g.id}>{g.name}{cards.some((x) => x !== g && x.name === g.name) ? ` (${cards.filter((x) => x.name === g.name).indexOf(g) + 1})` : ""}, {Math.round(g.vramMb / 1024)} GB</option>)}</select></Line>
          <Line name="Use your cards" text={{
            apart: "Each card runs its own model, so chat, code and pictures can work at the same time without unloading each other. A model too big for one card uses both.",
            share: "One model at a time. One that fits on a single card runs there, as that is faster. Bigger ones spread over both. Pictures use the main card.",
            one: "Everything runs on the main card. The others stay free for games and other programs.",
          }[s.cards]}><Choice label="Use your cards" value={s.cards} onChange={(cards) => void saveSettings({ cards })} options={[{ value: "apart", label: "Both, multitask" }, { value: "share", label: "Both, one model" }, { value: "one", label: "Main only" }]} /></Line>
          {s.cards !== "one" && s.backend === "cuda" && cards.some((g) => g.vendor !== "nvidia") && <div class="err">CUDA only sees NVIDIA cards. Pick Vulkan below to use both.</div>}
          {s.cards !== "one" && s.backend === "cpu" && <div class="err">Your cards are not used while models run with CPU only. Pick Automatic below.</div>}
        </>}
        <Line name="Keep models in memory" text={s.keepReady ? (o.ready.length ? `Switching to these does not wait for the disk: ${o.ready.join(", ")}.` : "Reads the models you use into spare memory, so switching does not wait for the disk. Needs more than about 8 GB free.") : "Models are read from the disk each time you switch."}><Switch label="Keep models in memory" on={s.keepReady} onChange={(keepReady) => void saveSettings({ keepReady })} /></Line>
        <Line name="Run models with" text={o.engines.length ? `Installed: ${o.engines.map((e) => `${e.engine} engine ${e.tag}, ${e.backend}`).join("; ")}` : "Engines download with your first model."}>
          <select aria-label="Run models with" value={s.backend} onChange={(e) => void saveSettings({ backend: e.currentTarget.value as Backend })}>{(Object.keys(ENGINE) as Backend[]).map((b) => <option value={b}>{ENGINE[b]}</option>)}</select>
        </Line>
        <Line name="Update the engines" text="Newer engines support newer models."><Button small onClick={async () => { for (const e of o.engines) await act("download_engine", { engine: e.engine }); toast("Updating the engines. Progress is on the Models page."); }}>Update engines</Button></Line>
        <Line name="Chat memory" text="How much of a chat and its files the model can keep in mind. More uses more graphics memory."><Ctx label="Chat memory" value={s.context} onChange={(context) => void saveSettings({ context })} /></Line>
        <Line name="Claude Code memory" text="Claude Code needs at least 32,768."><Ctx label="Claude Code memory" value={s.claudeContext} onChange={(claudeContext) => void saveSettings({ claudeContext })} /></Line>
        <Line name="Free memory after" text="Unloads the model when you have not used it for a while."><select aria-label="Free memory after" value={s.idleMinutes} onChange={(e) => void saveSettings({ idleMinutes: Number(e.currentTarget.value) })}>{[5, 15, 30, 60].map((n) => <option value={n}>{n} minutes</option>)}<option value={0}>Never</option></select></Line>
      </section>
      <section>
        <h2>Downloads</h2>
        <Line name="Models are kept in" text={<span class="selectable">{s.modelsDir}</span>}><Button small onClick={() => confirm("Change the models folder?", "Models you already have stay in the old folder. Move them to the new one yourself to keep using them.", "Choose folder", () => void folder("modelsDir"))}>Change</Button></Line>
        <Line name="Hugging Face token" text="Only for models that make you accept terms first. Stored on this PC."><Field type="password" label="Hugging Face token" value={s.hfToken} placeholder="hf_..." onSave={(hfToken) => void saveSettings({ hfToken })} /></Line>
      </section>
      <section>
        <h2>Connections</h2>
        <Line name="Local port" text="For Claude Code and other programs. If another program uses it, Lumus takes the next free one."><Field type="number" label="Local port" min={1024} max={65535} value={String(s.gatewayPort)} onSave={(v) => void saveSettings({ gatewayPort: Math.min(65535, Math.max(1024, Number(v) || 4517)) })} /></Line>
        <Line name="Programs made for Ollama" text={o.ollamaError && s.ollama ? undefined : s.ollama ? "On. They find your models at http://127.0.0.1:11434, where Ollama would be. Any program on this PC can use it without a key. Websites cannot." : "Lumus answers in place of Ollama, so programs that only know Ollama work with your models. Close Ollama first if you have it."}><Switch label="Programs made for Ollama" on={s.ollama} onChange={(ollama) => void saveSettings({ ollama })} /></Line>
        {s.ollama && o.ollamaError && <div class="err">{o.ollamaError}</div>}
        <Line name="Let other devices in" text={s.network ? <>On. Devices in your network reach your models at <span class="selectable">http://{o.networkAddress ?? "the address of this PC"}:{s.gatewayPort}/v1</span> with your key. What they send is not encrypted, so only use this at home.</> : "Computers and phones in your home network can use your models with your key. Windows asks once if you allow it."}><Switch label="Let other devices in" on={s.network} onChange={(network) => void saveSettings({ network })} /></Line>
        <Line name="Private key" text="Make a new one if you shared it by accident. Claude Code gets the new key by itself; other programs need it from you."><Button small onClick={() => confirm("Make a new key?", "Other programs stop working until you give them the new key. Claude Code only needs a restart.", "Make new key", async () => { await act("new_key"); await refresh(); })}>New key</Button></Line>
        <div class="line tall">
          <div><b>Other programs</b><p>Anything that works with the OpenAI or Anthropic API can use your models at this address. That covers chat, code, pictures, reading aloud, dictation and embeddings.</p></div>
          <dl class="addr">
            <dt>OpenAI address</dt><dd class="selectable">http://127.0.0.1:{s.gatewayPort}/v1</dd>
            <dt>Anthropic address</dt><dd class="selectable">http://127.0.0.1:{s.gatewayPort}</dd>
            <dt>Models</dt><dd class="selectable">{["lumus-code", "lumus-chat", ...s.ownModels.map((m) => m.id)].join(", ")}</dd>
            <dt>Key</dt><dd><Button small icon="copy" onClick={() => void copy(s.gatewayToken, "Key copied.")}>Copy key</Button></dd>
          </dl>
        </div>
      </section>
      <section>
        <h2>About</h2>
        <Line name={`Lumus ${o.version}`} text={u ? (updateReady.value ? `Version ${u.version} is downloaded. It installs when you close Lumus.` : `Version ${u.version} is available.`) : undefined}>
          {u ? <Button small kind="primary" onClick={() => (u.automatic ? void act("install_update") : void act("open_link", { url: u.url }))}>{u.automatic ? "Restart and update" : "Open download page"}</Button> : <Button small disabled={looking} onClick={() => void check()}>{looking ? "Checking" : "Check for updates"}</Button>}
        </Line>
        {u?.notes && <pre class="notes selectable">{u.notes}</pre>}
        <Line name="Update automatically" text="New versions download in the background and install when you close Lumus."><Switch label="Update automatically" on={s.checkUpdates} onChange={(checkUpdates) => void saveSettings({ checkUpdates })} /></Line>
        <Line name="Privacy" text="No account and no tracking. Chats, pictures and files stay on this PC. Lumus goes online only to download models and engines, search Hugging Face and check for updates."><Button small onClick={() => void act("show_path", { path: o.dataDir })}>Open data folder</Button></Line>
        <Line name="Look for new models" text="Opening the Models page asks Hugging Face what is new, at most every three days. Your chat model picks the ones worth a look."><Switch label="Look for new models" on={s.findModels} onChange={(findModels) => void saveSettings({ findModels })} /></Line>
        <Line name="Something wrong?" text="The log shows what happened. It can contain file names and folder paths."><Button small onClick={async () => setLog(await call<string>("recent_log"))}>View log</Button><Button small onClick={() => void act("open_link", { url: "https://github.com/FerraroGage/lumus/issues" })}>Report a problem</Button></Line>
        <Line name="Set up again" text="Pick models from the start. Nothing is deleted."><Button small onClick={() => void saveSettings({ setupDone: false })}>Open setup</Button></Line>
      </section>
      {log !== null && <Dialog title="Log" wide onClose={() => setLog(null)}><pre class="log selectable">{log || "The log is empty."}</pre><footer><Button icon="copy" onClick={() => void copy(log)}>Copy</Button></footer></Dialog>}
    </div>
  );
}
