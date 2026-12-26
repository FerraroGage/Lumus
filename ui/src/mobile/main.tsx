import { render } from "preact";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "preact/hooks";
import { batch, signal } from "@preact/signals";
import "../style.css";
import "./mobile.css";
import { Icon, Mark, type IconName } from "../icons";
import { render as markdown } from "../markdown";
import { cancel, follow, info, messages, parseLink, Refused, start, type Said } from "./client";
import { chats as load, drop, keep, newId, save, saved, type Chat } from "./store";

/** What the Android side offers. Missing when the page runs in a browser. */
declare global {
  interface Window {
    LumusPhone?: { paste(): string; copy(text: string): void };
    lumusLink?: (link: string) => void;
    lumusBack?: () => boolean;
  }
}

const conn = signal(saved());
const up = signal<"yes" | "no" | "looking">("looking");
const chats = signal<Chat[]>([]);
const current = signal<Chat | null>(null);
const drawer = signal(false);
const linking = signal<string | null>(null);
const note = signal("");
/** Running answers by chat. */
const running = signal<Record<string, AbortController>>({});
const think = signal(localStorage.getItem("think") === "1");

let noteTimer = 0;
const tell = (t: string) => {
  note.value = t;
  clearTimeout(noteTimer);
  noteTimer = window.setTimeout(() => (note.value = ""), 4500);
};

const theme = matchMedia("(prefers-color-scheme: dark)");
const paint = () => (document.documentElement.dataset.theme = theme.matches ? "dark" : "light");
paint();
theme.addEventListener("change", paint);

async function look() {
  const c = conn.value;
  if (!c) return;
  if (up.value !== "yes") up.value = "looking";
  try {
    const i = await info(c.link);
    if (conn.value?.link !== c.link) return;
    conn.value = { link: c.link, info: i };
    save(conn.value);
    up.value = "yes";
  } catch {
    if (conn.value?.link === c.link) up.value = "no";
  }
}

function put(c: Chat, store = true) {
  batch(() => {
    chats.value = [c, ...chats.value.filter((x) => x.id !== c.id)].sort((a, b) => b.updated - a.updated);
    if (current.value?.id === c.id) current.value = c;
  });
  if (store) void keep(c).catch(() => tell("This chat could not be saved. The phone may be full."));
}

/** Collects the answer to the last message of a chat. */
async function collect(c: Chat, first: boolean) {
  const g = conn.value;
  if (!g || !c.job || running.value[c.id]) return;
  const stop = new AbortController();
  running.value = { ...running.value, [c.id]: stop };
  const job = c.job;
  const asked = c.messages;
  let last: Said = { role: "assistant", text: "", thinking: "" };
  const now = () => chats.value.find((x) => x.id === c.id);
  let problem = "";
  try {
    if (first) await start(g.link, job, { messages: messages(asked, g.info), chat_template_kwargs: { enable_thinking: think.value } }, stop.signal);
    const r = await follow(g.link, job, (text, thinking) => {
      last = { role: "assistant", text, thinking };
      const n = now();
      if (n) put({ ...n, messages: [...asked, last] }, false);
    }, stop.signal);
    last = { role: "assistant", text: r.text, thinking: r.thinking };
    if (r.cut) problem = "The answer got too long and was cut off.";
    up.value = "yes";
  } catch (e) {
    if (!stop.signal.aborted) problem = e instanceof Refused ? e.message : "The answer could not be read.";
  }
  cancel(g.link, job);
  const { [c.id]: _gone, ...rest } = running.value;
  running.value = rest;
  const n = now();
  if (!n) return;
  put({ ...n, job: undefined, updated: Date.now(), messages: last.text || last.thinking ? [...asked, last] : asked });
  if (problem) {
    tell(problem);
    void look();
  }
}

function send(text: string, image?: string) {
  const old = current.value;
  const c: Chat = {
    id: old?.id ?? newId(),
    title: old?.title ?? (text.trim().split("\n")[0].slice(0, 48) || "Picture"),
    updated: Date.now(),
    messages: [...(old?.messages ?? []), { role: "user", text: text.trim(), image }],
    job: newId(),
  };
  current.value = c;
  put(c);
  void collect(c, true);
}
function again(c: Chat) {
  const messages = [...c.messages];
  while (messages.at(-1)?.role === "assistant") messages.pop();
  if (!messages.length) return;
  const n = { ...c, messages, job: newId() };
  put(n);
  void collect(n, true);
}
function remove(c: Chat) {
  running.value[c.id]?.abort();
  chats.value = chats.value.filter((x) => x.id !== c.id);
  if (current.value?.id === c.id) current.value = null;
  void drop(c.id);
}

const Button = ({ icon, label, ...p }: { icon: IconName; label: string; onClick: () => void; class?: string; disabled?: boolean }) => (
  <button type="button" aria-label={label} {...p} class={`round ${p.class ?? ""}`}><Icon name={icon} size={22} /></button>
);

function Connect({ given, onDone }: { given: string; onDone?: () => void }) {
  const [text, setText] = useState(given);
  const [wait, setWait] = useState(false);
  const [err, setErr] = useState("");
  const go = async (t: string) => {
    setErr("");
    setWait(true);
    try {
      const link = parseLink(t);
      const i = await info(link);
      batch(() => {
        conn.value = { link, info: i };
        up.value = "yes";
      });
      save(conn.value);
      tell(`Connected to ${i.model}.`);
      onDone?.();
    } catch (e) {
      setErr(e instanceof Refused ? e.message : "This did not work. Try again.");
    }
    setWait(false);
  };
  const paste = () => {
    const t = window.LumusPhone?.paste() ?? "";
    if (!t) return setErr("There is no Lumus link on the clipboard. Press Copy the link in the notebook first.");
    setText(t);
    void go(t);
  };
  return (
    <div class="connect-phone">
      <Mark size={84} lit={wait} />
      <h1>Connect a GPU</h1>
      <p>Lumus chats with a model that runs on a borrowed graphics card, such as one from Google Colab.</p>
      <ol>
        <li>Open <a href="https://colab.research.google.com/github/FerraroGage/Lumus/blob/main/remote/Lumus_GPU.ipynb">the Lumus notebook</a>, here or on a computer.</li>
        <li>Pick a model, press play and wait for the link.</li>
        <li>Copy the link and come back here.</li>
      </ol>
      {window.LumusPhone && <button type="button" class="btn primary big" disabled={wait} onClick={paste}>{wait ? "Connecting" : "Paste link"}</button>}
      <form onSubmit={(e) => { e.preventDefault(); void go(text); }}>
        <input aria-label="Link" placeholder="lumus://connect?..." autocomplete="off" autocapitalize="off" spellcheck={false} value={text} onInput={(e) => setText(e.currentTarget.value)} />
        <button type="submit" class="btn" disabled={wait || !text.trim()}>Connect</button>
      </form>
      {err && <p class="err" role="alert">{err}</p>}
      <p class="hint">What you type goes to that computer through a Cloudflare tunnel. Google limits using Colab from other apps, above all on its free plan, and can stop it or restrict your account. <a href="https://research.google.com/colaboratory/faq.html">Read the rules</a> first.</p>
      {onDone && <button type="button" class="btn quiet" onClick={onDone}>Cancel</button>}
    </div>
  );
}

function Drawer() {
  const c = conn.value!;
  return (
    <div class="drawer-back" onClick={(e) => e.target === e.currentTarget && (drawer.value = false)}>
      <aside class="drawer" aria-label="Chats">
        <header><Mark size={30} /><b>Lumus</b><span class="grow" /><Button icon="x" label="Close" onClick={() => (drawer.value = false)} /></header>
        <button type="button" class="new-chat" onClick={() => batch(() => { current.value = null; drawer.value = false; })}><Icon name="plus" />New chat</button>
        <nav>
          {chats.value.map((x) => (
            <div class={`row${current.value?.id === x.id ? " on" : ""}`} key={x.id}>
              <button type="button" onClick={() => batch(() => { current.value = x; drawer.value = false; })}>{running.value[x.id] && <span class="lamp" />}<span>{x.title}</span></button>
              <Button icon="trash" label={`Delete ${x.title}`} onClick={() => confirm(`Delete "${x.title}"?`) && remove(x)} />
            </div>
          ))}
          {!chats.value.length && <p class="hint">Your chats show up here. They stay on this phone.</p>}
        </nav>
        <footer>
          <p><span class={`lamp${up.value === "yes" ? "" : " off"}`} /> <b>{c.info.model}</b><br />{up.value === "yes" ? `On ${c.info.gpu ?? "another computer"}` : up.value === "no" ? "Does not answer" : "Looking for it"}</p>
          <button type="button" class="btn small" onClick={() => batch(() => { linking.value = ""; drawer.value = false; })}>New link</button>
          <button type="button" class="btn small quiet" onClick={() => { save(null); batch(() => { conn.value = null; drawer.value = false; }); }}>Disconnect</button>
        </footer>
      </aside>
    </div>
  );
}

function Bubble({ m, busy, retry }: { m: Said; busy: boolean; retry?: () => void }) {
  const html = useMemo(() => (m.role === "assistant" ? markdown(m.text) : ""), [m.text]);
  if (m.role === "user") return <div class="you">{m.image && <img src={m.image} alt="Attached picture" />}{m.text && <p class="selectable">{m.text}</p>}</div>;
  return (
    <div class="it">
      {m.thinking && <details><summary>{busy && !m.text ? "Thinking" : "Thoughts"}</summary><p class="selectable">{m.thinking}</p></details>}
      <div class="md selectable" dangerouslySetInnerHTML={{ __html: html }} />
      {!busy && <div class="tools"><Button icon="copy" label="Copy answer" onClick={() => copy(m.text)} />{retry && <Button icon="retry" label="Try again" onClick={retry} />}</div>}
    </div>
  );
}
const copy = (t: string) => {
  if (window.LumusPhone) window.LumusPhone.copy(t);
  else void navigator.clipboard?.writeText(t);
  tell("Copied.");
};

/** Small enough to send quickly, big enough to read text in. */
async function shrink(f: File): Promise<string> {
  const b = await createImageBitmap(f);
  const k = Math.min(1, 1280 / Math.max(b.width, b.height));
  const c = document.createElement("canvas");
  c.width = Math.round(b.width * k);
  c.height = Math.round(b.height * k);
  const g = c.getContext("2d")!;
  g.fillStyle = "#fff";
  g.fillRect(0, 0, c.width, c.height);
  g.drawImage(b, 0, 0, c.width, c.height);
  return c.toDataURL("image/jpeg", 0.85);
}

function Composer({ busy }: { busy: boolean }) {
  const [text, setText] = useState("");
  const [image, setImage] = useState<string>();
  const box = useRef<HTMLTextAreaElement>(null);
  const file = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => {
    const b = box.current!;
    b.style.height = "0";
    b.style.height = `${Math.min(b.scrollHeight, 160)}px`;
  }, [text]);
  const go = () => {
    if (busy || (!text.trim() && !image)) return;
    send(text, image);
    setText("");
    setImage(undefined);
  };
  return (
    <div class="write">
      {image && <div class="picked"><img src={image} alt="Picture to send" /><Button icon="x" label="Remove picture" onClick={() => setImage(undefined)} /></div>}
      <textarea ref={box} rows={1} placeholder="Message" aria-label="Message" value={text} onInput={(e) => setText(e.currentTarget.value)} />
      <div class="write-row">
        {conn.value!.info.vision && <Button icon="images" label="Add a picture" onClick={() => file.current?.click()} />}
        <input ref={file} type="file" accept="image/*" hidden onChange={(e) => { const f = e.currentTarget.files?.[0]; e.currentTarget.value = ""; if (f) shrink(f).then(setImage, () => tell("This picture could not be opened.")); }} />
        <button type="button" class={`chip${think.value ? " on" : ""}`} aria-pressed={think.value} onClick={() => { think.value = !think.value; localStorage.setItem("think", think.value ? "1" : "0"); }}>Think longer</button>
        <span class="grow" />
        {busy ? <Button icon="stop" label="Stop" class="go" onClick={() => running.value[current.value!.id]?.abort()} /> : <Button icon="send" label="Send" class="go" disabled={!text.trim() && !image} onClick={go} />}
      </div>
    </div>
  );
}

function Talk() {
  const c = current.value;
  const busy = !!c && !!running.value[c.id];
  const list = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const down = () => { const l = list.current; if (l) l.scrollTop = l.scrollHeight; };
  useLayoutEffect(() => { stick.current = true; down(); }, [c?.id, c?.messages.filter((m) => m.role === "user").length]);
  useLayoutEffect(() => { if (stick.current) down(); });
  const last = c?.messages.at(-1);
  return (
    <div class="talk-phone">
      <header class="top">
        <Button icon="chat" label="Chats and connection" onClick={() => (drawer.value = true)} />
        <div><b>{c?.title ?? "New chat"}</b><small>{up.value === "no" ? "Not connected" : conn.value!.info.model}</small></div>
        <Button icon="plus" label="New chat" onClick={() => (current.value = null)} />
      </header>
      {up.value === "no" && <button type="button" class="lost" onClick={() => (linking.value = "")}>The GPU does not answer. Tap to connect with a new link.</button>}
      <div class="list-phone" ref={list} onScroll={(e) => { const l = e.currentTarget; stick.current = l.scrollHeight - l.scrollTop - l.clientHeight < 60; }}
        onClick={(e) => { const b = (e.target as HTMLElement).closest("[data-copy]"); if (b) copy(b.closest(".code")?.querySelector("code")?.textContent ?? ""); }}>
        {!c && <div class="hello"><Mark size={96} /><h1>What do you need?</h1></div>}
        {c?.messages.map((m, i) => <Bubble key={i} m={m} busy={busy && i === c.messages.length - 1} retry={i === c.messages.length - 1 && m.role === "assistant" ? () => again(c) : undefined} />)}
        {busy && last?.role === "user" && <p class="waiting"><Mark size={26} lit /> Waiting for the first words</p>}
        {c && !busy && last?.role === "user" && <button type="button" class="btn" onClick={() => again(c)}><Icon name="retry" />Try again</button>}
      </div>
      <Composer busy={busy} />
    </div>
  );
}

function App() {
  useEffect(() => {
    void load().then((l) => {
      chats.value = l;
      // Answers go on over there while the app is closed.
      for (const c of l) if (c.job) void collect({ ...c, messages: c.messages.at(-1)?.role === "assistant" ? c.messages.slice(0, -1) : c.messages }, false);
    }, () => tell("Your chats could not be opened."));
    void look();
    const back = () => { if (document.visibilityState === "visible" && !Object.keys(running.value).length) void look(); };
    document.addEventListener("visibilitychange", back);
    return () => document.removeEventListener("visibilitychange", back);
  }, []);
  return (
    <>
      {!conn.value ? <Connect key={linking.value ?? ""} given={linking.value ?? ""} />
        : linking.value !== null ? <Connect key={linking.value} given={linking.value} onDone={() => (linking.value = null)} />
        : <Talk />}
      {conn.value && drawer.value && <Drawer />}
      {note.value && <div class="note" role="status">{note.value}</div>}
    </>
  );
}

window.lumusLink = (l) => (linking.value = l);
window.lumusBack = () => {
  if (drawer.value) drawer.value = false;
  else if (linking.value !== null && conn.value) linking.value = null;
  else if (current.value) current.value = null;
  else return false;
  return true;
};
render(<App />, document.getElementById("app")!);
