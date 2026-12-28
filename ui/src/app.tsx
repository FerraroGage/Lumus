import { useEffect, useState } from "preact/hooks";
import { save } from "@tauri-apps/plugin-dialog";
import { activeDownloads, act, call, busy, chats, current, dismiss, downloads, loadChats, newChat, openChat, nudge, overview, page, saveSettings, settings, startError, toast, toasts, update, updateReady, updating, type Page } from "./state";
import { when, left } from "./format";
import { useSlide } from "./motion";
import { Icon, Mark, type IconName } from "./icons";
import { Lamp } from "./lamp";
import { Palette, palette } from "./palette";
import { Confirm, confirm, Dialog, Field, IconButton, Menu, Meter } from "./ui";
import { ChatPage } from "./chat";
import { LibraryPage } from "./library";
import { ModelsPage } from "./models";
import { ConnectPage } from "./connect";
import { SettingsPage } from "./settings";
import { Setup } from "./setup";
import type { ChatInfo, Found } from "./types";

const NAV: { id: Page; label: string; icon: IconName }[] = [
  { id: "library", label: "Library", icon: "library" },
  { id: "models", label: "Models", icon: "models" },
  { id: "connect", label: "Connectors", icon: "connect" },
  { id: "settings", label: "Settings", icon: "settings" },
];

export async function exportChat(c: { id: string; title: string }) {
  const to = await save({ defaultPath: `${c.title.replace(/[^\p{L}\p{N} _-]+/gu, "").trim().slice(0, 60) || "Chat"}.md`, filters: [{ name: "Markdown", extensions: ["md"] }] });
  if (to && (await act("export_chat", { id: c.id, to })) !== undefined) toast("Saved.");
}
export const removeChat = (c: { id: string; title: string }) =>
  confirm("Delete this chat?", `"${c.title}" will be gone for good. Files it made in your projects stay.`, "Delete chat", async () => {
    await act("delete_chat", { id: c.id });
    if (current.value?.id === c.id) newChat();
    await loadChats();
  });

/** Shows the words that were looked for inside a longer text. */
const Marked = ({ text, ask }: { text: string; ask: string }) => {
  const words = ask.toLowerCase().split(/\s+/).filter(Boolean).map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  if (!words.length) return <>{text}</>;
  return <>{text.split(new RegExp(`(${words.join("|")})`, "gi")).map((t, i) => (i % 2 ? <mark>{t}</mark> : t))}</>;
};

function ChatList() {
  const [q, setQ] = useState("");
  const [found, setFound] = useState<Found[] | null>(null);
  const [renaming, setRenaming] = useState<ChatInfo | null>(null);
  const ask = q.trim();
  useEffect(() => {
    if (ask.length < 2) return setFound(null);
    let on = true;
    const t = setTimeout(() => void call<Found[]>("search_chats", { ask }).then((f) => on && setFound(f), () => {}), 160);
    return () => { on = false; clearTimeout(t); };
  }, [ask, chats.value]);
  const pin = async (c: ChatInfo) => { if ((await act("pin_chat", { id: c.id, pinned: !c.pinned })) !== undefined) await loadChats(); };
  const list = ask.length < 2 ? [...chats.value].sort((a, b) => Number(b.pinned ?? false) - Number(a.pinned ?? false)) : [];
  let group = "";
  return (
    <div class="chats">
      {chats.value.length > 3 && (
        <label class="find">
          <Icon name="search" size={15} />
          <input placeholder="Search your chats" value={q} onInput={(e) => setQ(e.currentTarget.value)} onKeyDown={(e) => e.key === "Escape" && setQ("")} />
          {q && <IconButton icon="x" label="Clear the search" size={13} onClick={() => setQ("")} />}
        </label>
      )}
      <nav aria-label="Chats">
        {list.map((c) => {
          const g = c.pinned ? "Pinned" : when(c.updated);
          const head = g !== group && <h3>{(group = g)}</h3>;
          const on = page.value === "chat" && current.value?.id === c.id;
          return (
            <>
              {head}
              <div class={`chat-row${on ? " on" : ""}`} key={c.id}>
                <button type="button" class="chat-link" title={c.title} aria-current={on ? "page" : undefined} onClick={() => void openChat(c.id)} onDblClick={() => setRenaming(c)}>
                  {busy.value.has(c.id) && <span class="lamp" aria-label="Working" />}
                  <span>{c.title}</span>
                </button>
                <Menu icon="dots" label={`More for ${c.title}`} items={() => [
                  { icon: "pin", label: c.pinned ? "Unpin" : "Pin to the top", run: () => void pin(c) },
                  { icon: "pencil", label: "Rename", run: () => setRenaming(c) },
                  { icon: "down", label: "Save as a file", run: () => void exportChat(c) },
                  { icon: "trash", label: "Delete", bad: true, run: () => removeChat(c) },
                ]} />
              </div>
            </>
          );
        })}
        {found?.map((f) => (
          <button type="button" class="found" key={f.id} onClick={() => void openChat(f.id)}>
            <b><Marked text={f.title} ask={ask} /></b>
            {f.text && <small><Marked text={f.text} ask={ask} /></small>}
          </button>
        ))}
        {found?.length === 0 && <p class="none">No chat has these words.</p>}
      </nav>
      {renaming && (
        <Dialog title="Rename chat" onClose={() => setRenaming(null)}>
          <Field label="Chat name" value={renaming.title} onSave={async (title) => {
            await act("rename_chat", { id: renaming.id, title });
            if (current.value?.id === renaming.id) current.value = { ...current.value, title };
            setRenaming(null);
            await loadChats();
          }} />
        </Dialog>
      )}
    </div>
  );
}

function Side() {
  const o = overview.value!;
  const act1 = activeDownloads.value[0] ?? downloads.value.find((d) => d.status === "failed");
  const on = !!o.loaded || !!o.remote?.up || busy.value.size > 0;
  const nav = useSlide<HTMLElement>(`${page.value} ${!current.value}`);
  return (
    <aside class="side">
      <div class={`brand${o.settings.look.lamp ? " with-lamp" : ""}`}>
        {o.settings.look.lamp ? <Lamp cord={30} size={40} on={on} works={busy.value.size > 0} /> : <Mark size={27} lit={busy.value.size > 0} />}
        <span>Lumus</span>
        <button type="button" class="quick" title="Search and do anything (Ctrl+K)" onClick={() => (palette.value = true)}><Icon name="search" size={15} /><kbd>Ctrl K</kbd></button>
      </div>
      <nav ref={nav} class="nav slide" aria-label="Pages">
        <button type="button" class={`new${page.value === "chat" && !current.value ? " on" : ""}`} onClick={() => newChat()} title="New chat (Ctrl+N)"><Icon name="plus" />New chat</button>
        {NAV.map((n) => (
          <button type="button" class={page.value === n.id ? "on" : ""} aria-current={page.value === n.id ? "page" : undefined} onClick={() => { if (page.value !== n.id) nudge(0.45); page.value = n.id; }}>
            <Icon name={n.icon} />
            {n.label}
          </button>
        ))}
      </nav>
      <ChatList />
      <div class="side-foot">
        {act1 && (
          <button type="button" class={`side-dl ${act1.status}`} onClick={() => (page.value = "models")}>
            <span>{act1.status === "failed" ? `${act1.name} did not finish` : act1.status === "checking" ? `Checking ${act1.name}` : `Downloading ${act1.name}`}</span>
            <Meter value={act1.done / act1.total} label={act1.name} />
            <small>{left(act1.done, act1.total, act1.speed)}</small>
          </button>
        )}
        {update.value && (
          <button type="button" class="side-dl" onClick={() => (page.value = "settings")}>
            <span>{updateReady.value ? `Version ${update.value.version} installs when you close Lumus` : `Version ${update.value.version} is available`}</span>
          </button>
        )}
        <div class="loaded">
          <span class={`lamp${o.loaded || o.remote?.up ? (busy.value.size ? " at-work" : "") : " off"}`} />
          <span class="loaded-name" title={[o.loaded, o.ready.length > 0 && `Kept in memory: ${o.ready.join(", ")}`].filter(Boolean).join("\n")}>{o.loaded ?? (o.remote?.up ? `${o.remote.model}, remote` : "No model loaded")}</span>
          {o.loaded && !busy.value.size && <button type="button" class="link" onClick={() => void act("unload")} title="Free the graphics memory">Unload</button>}
        </div>
      </div>
    </aside>
  );
}

export function App() {
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
      const n = Number(e.key);
      const size = settings.value?.look.size ?? 100;
      const zoom = (to: number) => void saveSettings({ look: { ...settings.value!.look, size: Math.max(80, Math.min(150, to)) } });
      if (e.key === "n") newChat();
      else if (e.key === "k") { if (settings.value?.setupDone) palette.value = !palette.value; }
      else if (e.key === "+" || e.key === "=") zoom(size + 10);
      else if (e.key === "-") zoom(size - 10);
      else if (e.key === "0") zoom(100);
      else if (n >= 1 && n <= NAV.length) page.value = NAV[n - 1].id;
      else if (e.key === ",") page.value = "settings";
      else return;
      e.preventDefault();
    };
    addEventListener("keydown", key);
    return () => removeEventListener("keydown", key);
  }, []);

  if (startError.value) return <main class="fatal"><h1>Lumus could not start</h1><p class="selectable">{startError.value}</p></main>;
  const o = overview.value;
  if (!o) return <main class="fatal" aria-busy="true"><Mark size={56} lit /></main>;
  const p = page.value;
  return (
    <>
      {o.settings.setupDone ? (
        <div class="shell">
          <Side />
          <main class="main">
            {p === "chat" && <ChatPage />}
            {p === "library" && <LibraryPage />}
            {p === "models" && <ModelsPage />}
            {p === "connect" && <ConnectPage />}
            {p === "settings" && <SettingsPage />}
          </main>
        </div>
      ) : <Setup />}
      <Confirm />
      {palette.value && <Palette />}
      {updating.value && (
        <div class="updating" role="status">
          <h2>Downloading the update</h2>
          <Meter value={updating.value.done / updating.value.total} label="Update" />
          <p>Lumus will close and open again on its own.</p>
        </div>
      )}
      <div class="toasts" role="status" aria-live="polite">
        {toasts.value.map((t) => (
          <div class={`toast${t.bad ? " bad" : ""}${t.out ? " out" : ""}`} key={t.id}>
            <span>{t.text}</span>
            {t.action && <button type="button" class="link" onClick={() => { t.action!.run(); dismiss(t.id); }}>{t.action.label}</button>}
            <IconButton icon="x" label="Dismiss" size={14} onClick={() => dismiss(t.id)} />
          </div>
        ))}
      </div>
    </>
  );
}
