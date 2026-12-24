import type { ComponentChildren } from "preact";
import { useState } from "preact/hooks";
import { open } from "@tauri-apps/plugin-dialog";
import { act, call, overview, refresh, saveSettings, toast, update, updateReady } from "./state";
import { Button, Choice, confirm, copy, Dialog, Field, Switch } from "./ui";
import type { Backend, Update } from "./types";

const Line = ({ name, text, children }: { name: string; text?: ComponentChildren; children: ComponentChildren }) => (
  <div class="line"><div><b>{name}</b>{text && <p>{text}</p>}</div><div class="line-act">{children}</div></div>
);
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
  return (
    <div class="page settings">
      <header class="page-head"><h1>Settings</h1></header>
      <section>
        <h2>General</h2>
        <Line name="Look"><Choice label="Look" value={s.theme} onChange={(theme) => void saveSettings({ theme })} options={[{ value: "system", label: "Same as Windows" }, { value: "light", label: "Light" }, { value: "dark", label: "Dark" }]} /></Line>
        <Line name="Changing files" text="Commands always ask first, whichever you pick."><Choice label="Changing files" value={s.editMode} onChange={(editMode) => void saveSettings({ editMode })} options={[{ value: "ask", label: "Ask me first" }, { value: "auto", label: "Save right away" }]} /></Line>
        <Line name="Think before answering" text="Thinking gives better answers to hard questions and takes longer."><Choice label="Think before answering" value={s.thinking} onChange={(thinking) => void saveSettings({ thinking })} options={[{ value: "auto", label: "When it helps" }, { value: "always", label: "Always" }, { value: "never", label: "Never" }]} /></Line>
        <Line name="Voice" text="Used when you ask to hear something."><select aria-label="Voice" value={s.voice} onChange={(e) => void saveSettings({ voice: Number(e.currentTarget.value) })}>{Array.from({ length: 10 }, (_, i) => <option value={i}>{i < 5 ? `Woman ${i + 1}` : `Man ${i - 4}`}</option>)}</select></Line>
        <Line name="New projects go in" text={<span class="selectable">{s.projectsDir}</span>}><Button small onClick={() => void folder("projectsDir")}>Change</Button></Line>
        <div class="line tall"><div><b>Your instructions</b><p>Added to every chat. For example, how you like answers or which language to code in.</p></div><Field area label="Your instructions" value={s.instructions} onSave={(instructions) => void saveSettings({ instructions })} /></div>
      </section>
      <section>
        <h2>Performance</h2>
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
        <Line name="Local port" text="For Claude Code and other programs. Takes effect after a restart."><Field type="number" label="Local port" min={1024} max={65535} value={String(s.gatewayPort)} onSave={(v) => void saveSettings({ gatewayPort: Math.min(65535, Math.max(1024, Number(v) || 4517)) })} /></Line>
        <Line name="Private key" text="Make a new one if you shared it by accident. Connected programs need the new key."><Button small onClick={() => confirm("Make a new key?", "Claude Code and other connected programs stop working until you connect them again.", "Make new key", async () => { await act("new_key"); await refresh(); })}>New key</Button></Line>
      </section>
      <section>
        <h2>About</h2>
        <Line name={`Lumus ${o.version}`} text={u ? (updateReady.value ? `Version ${u.version} is downloaded. It installs when you close Lumus.` : `Version ${u.version} is available.`) : undefined}>
          {u ? <Button small kind="primary" onClick={() => (u.automatic ? void act("install_update") : void act("open_link", { url: u.url }))}>{u.automatic ? "Restart and update" : "Open download page"}</Button> : <Button small disabled={looking} onClick={() => void check()}>{looking ? "Checking" : "Check for updates"}</Button>}
        </Line>
        {u?.notes && <pre class="notes selectable">{u.notes}</pre>}
        <Line name="Update automatically" text="New versions download in the background and install when you close Lumus."><Switch label="Update automatically" on={s.checkUpdates} onChange={(checkUpdates) => void saveSettings({ checkUpdates })} /></Line>
        <Line name="Privacy" text="No account and no tracking. Chats, pictures and files stay on this PC. Lumus goes online only to download models and engines, search Hugging Face and check for updates."><Button small onClick={() => void act("show_path", { path: o.dataDir })}>Open data folder</Button></Line>
        <Line name="Something wrong?" text="The log shows what happened. It can contain file names and folder paths."><Button small onClick={async () => setLog(await call<string>("recent_log"))}>View log</Button><Button small onClick={() => void act("open_link", { url: "https://github.com/FerraroGage/lumus/issues" })}>Report a problem</Button></Line>
        <Line name="Set up again" text="Pick models from the start. Nothing is deleted."><Button small onClick={() => void saveSettings({ setupDone: false })}>Open setup</Button></Line>
      </section>
      {log !== null && <Dialog title="Log" wide onClose={() => setLog(null)}><pre class="log selectable">{log || "The log is empty."}</pre><footer><Button icon="copy" onClick={() => void copy(log)}>Copy</Button></footer></Dialog>}
    </div>
  );
}
