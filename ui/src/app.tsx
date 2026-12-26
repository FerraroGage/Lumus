import { useEffect, useState } from "preact/hooks";
import { activeDownloads, act, busy, chats, current, dismiss, downloads, loadChats, newChat, openChat, overview, page, startError, toasts, update, updateReady, updating, type Page } from "./state";
import { when, left } from "./format";
import { useSlide } from "./motion";
import { Icon, Mark, type IconName } from "./icons";
import { Confirm, confirm, Dialog, Field, IconButton, Meter } from "./ui";
import { ChatPage } from "./chat";
import { LibraryPage } from "./library";
import { ModelsPage } from "./models";
import { ConnectPage } from "./connect";
import { SettingsPage } from "./settings";
import { Setup } from "./setup";
import type { ChatInfo } from "./types";

const NAV: { id: Page; label: string; icon: IconName }[] = [
  { id: "library", label: "Library", icon: "library" },
  { id: "models", label: "Models", icon: "models" },
  { id: "connect", label: "Connectors", icon: "connect" },
  { id: "settings", label: "Settings", icon: "settings" },
];

function ChatList() {
  const [q, setQ] = useState("");
  const [renaming, setRenaming] = useState<ChatInfo | null>(null);
  const list = chats.value.filter((c) => c.title.toLowerCase().includes(q.toLowerCase()));
  let group = "";
  const remove = (c: ChatInfo) =>
    confirm("Delete this chat?", `"${c.title}" will be gone for good. Files it made in your projects stay.`, "Delete chat", async () => {
      await act("delete_chat", { id: c.id });
      if (current.value?.id === c.id) newChat();
      await loadChats();
    });
  return (
    <div class="chats">
      {chats.value.length > 7 && (
        <label class="find">
          <Icon name="search" size={15} />
          <input placeholder="Find a chat" value={q} onInput={(e) => setQ(e.currentTarget.value)} />
        </label>
      )}
      <nav aria-label="Chats">
        {list.map((c) => {
          const g = when(c.updated);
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
                <IconButton icon="pencil" label={`Rename ${c.title}`} size={14} onClick={() => setRenaming(c)} />
                <IconButton icon="trash" label={`Delete ${c.title}`} size={14} onClick={() => remove(c)} />
              </div>
            </>
          );
        })}
        {q && !list.length && <p class="none">No chat matches.</p>}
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
  const nav = useSlide<HTMLElement>(`${page.value} ${!current.value}`);
  return (
    <aside class="side">
      <div class="brand">
        <Mark size={27} lit={busy.value.size > 0} />
        <span>Lumus</span>
      </div>
      <nav ref={nav} class="nav slide" aria-label="Pages">
        <button type="button" class={`new${page.value === "chat" && !current.value ? " on" : ""}`} onClick={() => newChat()} title="New chat (Ctrl+N)"><Icon name="plus" />New chat</button>
        {NAV.map((n) => (
          <button type="button" class={page.value === n.id ? "on" : ""} aria-current={page.value === n.id ? "page" : undefined} onClick={() => (page.value = n.id)}>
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
      if (e.key === "n") newChat();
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
