import { memo } from "./memo";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "preact/hooks";
import { signal } from "@preact/signals";
import { open } from "@tauri-apps/plugin-dialog";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { act, activeDownloads, answerOffer, busy, byId, call, done, downloadOf, current, edit, fork, installed, overview, page, pendingProject, retry, saveSettings, settings, queue, send, sendNext, setQueue, src, status, toast, type Way } from "./state";
import { base, size } from "./format";
import { Mic } from "./listen";
import { render } from "./markdown";
import { Seconds, Working } from "./doing";
import { glide } from "./motion";
import { Icon, Mark, type IconName } from "./icons";
import { Lamp } from "./lamp";
import { exportChat, removeChat } from "./app";
import { goTo } from "./sections";
import { Button, confirm, copy, IconButton, Menu, type Item } from "./ui";
import { Film, MediaBar, Sound, Viewer } from "./library";
import { FIT, Progress } from "./models";
import { ProjectPanel } from "./project";
import type { Effort, ImageInfo, Message, Part } from "./types";

type Route = "auto" | Exclude<Way, null>;
const route = signal<Route>("auto");
const drafts = new Map<string, string>();
export const panelOpen = signal(true);

export async function pickFolder(): Promise<string | null> {
  return (await open({ directory: true, title: "Choose a project folder" })) as string | null;
}
async function attachProject() {
  const p = await pickFolder();
  if (!p) return;
  const c = current.value;
  if (!c) pendingProject.value = p;
  else if ((await act("set_project", { id: c.id, path: p })) !== undefined) current.value = { ...c, project: p };
}

function onMarkdownClick(e: MouseEvent) {
  const t = e.target as HTMLElement;
  if (t.closest("[data-copy]")) void copy(t.closest(".code")!.querySelector("code")!.textContent ?? "");
  const a = t.closest("a");
  if (a) {
    e.preventDefault();
    void act("open_link", { url: a.getAttribute("href") ?? "" });
  }
}
export const Markdown = memo(({ text }: { text: string }) => {
  const html = useMemo(() => render(text), [text]);
  return <div class="md selectable" onClick={onMarkdownClick} dangerouslySetInnerHTML={{ __html: html }} />;
});

export const Diff = memo(({ text }: { text: string }) => (
  <pre class="diff selectable">
    {text.split("\n").map((l) => {
      if (l.startsWith("---") || l.startsWith("+++")) return null;
      const k = l[0] === "+" ? "add" : l[0] === "-" ? "del" : l.startsWith("@@") ? "at" : "";
      return <div class={k}>{l || " "}</div>;
    })}
  </pre>
));

/** What a model wants to know. One tap answers a single question. */
const Question = memo(({ p }: { p: Extract<Part, { type: "question" }> }) => {
  const [picked, setPicked] = useState<string[][]>(() => p.asks.map(() => []));
  const [own, setOwn] = useState<string[]>(() => p.asks.map(() => ""));
  const [sent, setSent] = useState(false);
  if (p.status !== "waiting") {
    return <dl class="asked">{p.asks.map((a) => <><dt>{a.question}</dt><dd>{a.answer || "Skipped"}</dd></>)}</dl>;
  }
  const put = <T,>(l: T[], i: number, v: T) => l.map((x, n) => (n === i ? v : x));
  const say = (answers: string[]) => { setSent(true); void act("reply", { id: p.id, answers }); };
  const all = (picks: string[][]) => p.asks.map((_, i) => [...picks[i], own[i].trim()].filter(Boolean).join(", "));
  const pick = (i: number, o: string) => {
    const now = picked[i].includes(o) ? picked[i].filter((x) => x !== o) : p.asks[i].many ? [...picked[i], o] : [o];
    const next = put(picked, i, now);
    setPicked(next);
    if (p.asks.length === 1 && !p.asks[0].many && now.length && !own[0].trim()) say(all(next));
  };
  return (
    <form class="question" onSubmit={(e) => { e.preventDefault(); if (all(picked).some(Boolean)) say(all(picked)); }}>
      {p.asks.map((a, i) => (
        <fieldset key={i} disabled={sent}>
          <legend>{a.question}{a.many && a.options.length > 0 && <small> Pick any that fit.</small>}</legend>
          {a.options.length > 0 && <div class="picks">{a.options.map((o) => <button type="button" class={`btn small${picked[i].includes(o) ? " on" : ""}`} aria-pressed={picked[i].includes(o)} onClick={() => pick(i, o)}>{o}</button>)}</div>}
          <input aria-label={`Your answer to: ${a.question}`} autocomplete="off" placeholder={a.options.length ? "Or write your own answer" : "Your answer"} value={own[i]} onInput={(e) => setOwn(put(own, i, e.currentTarget.value))} />
        </fieldset>
      ))}
      <div class="acts"><Button small kind="primary" type="submit" disabled={sent || !all(picked).some(Boolean)}>Answer</Button><Button small kind="quiet" disabled={sent} onClick={() => say([])}>Skip</Button></div>
    </form>
  );
});

const LABEL = { running: "", waiting: "Needs your OK", done: "", failed: "Failed", denied: "Not allowed" };
const Tool = memo(({ p }: { p: Extract<Part, { type: "tool" }> }) => {
  const waiting = p.status === "waiting";
  const [show, setShow] = useState(false);
  const cmd = p.name === "run_command";
  const self = p.name === "change_prompt";
  // What the card asks, and what its two ways to agree are called.
  const [ask, once, always] = cmd ? ["Run this command on your PC?", "Run it", "Always run this one"]
    : self ? ["Follow these instructions from now on?", "Save", ""]
    : p.name === "open_site" ? ["Let the chat use this site?", "Allow", ""]
    : p.name === "download" ? ["Download this file? It is saved in Downloads and not opened.", "Download", ""]
    : p.name === "browser" ? ["Do this on the page?", "Yes", "Allow on this site in this chat"]
    : p.name === "connector" ? ["Let the chat do this?", "Allow", "Always allow in this chat"]
    : ["Save this change?", "Save", "Save all in this chat"];
  const web = p.name === "browser" || p.name === "open_site" || p.name === "connector";
  const change = p.diff !== null && !cmd;
  const open = show || waiting;
  const lines = change ? p.diff!.split("\n") : [];
  const add = lines.filter((l) => l[0] === "+" && !l.startsWith("+++")).length;
  const del = lines.filter((l) => l[0] === "-" && !l.startsWith("---")).length;
  const say = (decision: string) => void act("answer", { id: p.id, decision });
  const more = change || !!p.output || (cmd && !!p.diff);
  return (
    <div class={`tool ${p.status}`}>
      <button type="button" class="tool-head" disabled={!more} aria-expanded={open} onClick={() => setShow(!show)}>
        <Icon name={web ? "connect" : cmd ? "terminal" : p.name === "download" ? "down" : p.name === "make_image" ? "images" : p.name === "make_sound" ? "speech" : p.name.includes("search") ? "search" : "file"} size={15} />
        <span class={cmd ? "tool-title mono" : "tool-title"}>{p.title}</span>
        {change && <span class="counts">{add > 0 && <b class="add">+{add}</b>} {del > 0 && <b class="del">-{del}</b>}</span>}
        {LABEL[p.status] && <span class="tool-state">{LABEL[p.status]}</span>}
        {p.status === "running" && <span class="lamp" aria-label="Running" />}
        {more && <span class={`caret${open ? " open" : ""}`}><Icon name="chevron" size={13} /></span>}
      </button>
      {open && more && (
        <div class="tool-body">
          {cmd && p.diff && <pre class="selectable">{p.diff}</pre>}
          {change && <Diff text={p.diff!} />}
          {p.output && !(change && p.status === "done") && <pre class="selectable">{p.output}</pre>}
        </div>
      )}
      {p.name === "download" && p.status === "done" && <div class="ask"><Button small icon="folder" onClick={() => void act("show_path", { path: p.output.split("\n")[0] })}>Show in folder</Button></div>}
      {waiting && (
        <div class="ask">
          <span>{ask}</span>
          <Button small kind="primary" onClick={() => say("allow")}>{once}</Button>
          {always && <Button small onClick={() => say("always")}>{always}</Button>}
          <Button small kind="quiet" onClick={() => say("deny")}>No</Button>
        </div>
      )}
    </div>
  );
});

/** The question "shall I download this?", with the download itself once the answer is yes. */
function Offer({ p, chat, message }: { p: Extract<Part, { type: "offer" }>; chat: string; message: string }) {
  const [asked, setAsked] = useState(false);
  const say = async (model: string | null) => { setAsked(true); await answerOffer(chat, message, model); setAsked(false); };
  const got = p.options.find((o) => o.id === p.chosen);
  const d = p.chosen ? downloadOf(p.chosen) : undefined;
  const ready = !!p.chosen && !!byId(p.chosen)?.installed;
  if (p.status === "done" || (p.status === "downloading" && ready)) return <p class="have-it"><Icon name="check" size={15} />{got?.name} is ready to use</p>;
  if (p.status === "downloading" && d && got) return <div class="offer"><b>{got.name}</b><Progress d={d} /></div>;
  if (p.status === "declined") return <p class="hint">Nothing was downloaded. <button type="button" class="link" onClick={() => (page.value = "models")}>See all models</button></p>;
  return (
    <div class="offer">
      <ul>
        {p.options.map((o, i) => (
          <li key={o.id}>
            <h3>{o.name}{o.uncensored && <em>Uncensored</em>}</h3>
            <p>{o.summary}</p>
            <small>{size(o.size)}, {FIT[o.fit].toLowerCase()}</small>
            <Button small kind={i === 0 ? "primary" : "plain"} disabled={asked} onClick={() => void say(o.id)}>Download</Button>
          </li>
        ))}
      </ul>
      <footer><Button small kind="quiet" disabled={asked} onClick={() => void say(null)}>Not now</Button><Button small kind="quiet" onClick={() => (page.value = "models")}>See all models</Button></footer>
    </div>
  );
}

/** One helper's part of a job. What it handed back can be opened. */
const Step = ({ p }: { p: Extract<Part, { type: "step" }> }) => (
  <details class={`tool step ${p.status}`} open={p.job === "compare" || (p.job === "chat" && p.status === "done")}>
    <summary class="tool-head">
      <span class="tool-title">{p.title}</span>
      {p.model !== p.title && <span class="step-by">{p.model}</span>}
      {p.status === "running" ? <span class="lamp" aria-label="Working" /> : p.status === "failed" ? <span class="tool-state">Failed</span> : <Icon name="check" size={14} />}
    </summary>
    {p.output && <div class="tool-body"><Markdown text={p.output} /></div>}
  </details>
);

const WHO: Record<Exclude<Way, null>, [string, IconName]> = { compare: ["Comparing", "scales"], connect: ["Using", "connect"], team: ["Team led", "team"], chat: ["Answering", "chat"], code: ["Coding", "file"], image: ["Drawing", "images"], video: ["Filming", "video"], speech: ["Reading aloud", "speech"], listen: ["Listening", "mic"], embed: ["Searching", "search"] };
const PartView = ({ p, live, chat, message }: { p: Part; live: boolean; chat: string; message: string }) => {
  const [big, setBig] = useState(false);
  switch (p.type) {
    case "text":
      return <Markdown text={p.text} />;
    case "thinking":
      return (
        <details class="thinking">
          <summary>{live ? "Thinking" : "Thought it through"}</summary>
          <div class="selectable">{p.text}</div>
        </details>
      );
    case "handoff":
      return (
        <div class="handoff"><Icon name={WHO[p.to][1]} size={16} />{WHO[p.to][0]} {p.to === "team" ? "by " : p.to === "connect" ? "" : "with "}{p.model}</div>
      );
    case "step":
      return <Step p={p} />;
    case "offer":
      return <Offer p={p} chat={chat} message={message} />;
    case "question":
      return <Question p={p} />;
    case "tool":
      return <Tool p={p} />;
    case "image":
      if (p.kind === "video") return <><Film m={p} /><MediaBar m={p} /></>;
      if (p.kind === "audio") return <><Sound m={p} /><MediaBar m={p} /></>;
      return (
        <>
          <button type="button" class="pic" onClick={() => setBig(true)}><img src={src(p.path)} alt={p.prompt} width={p.width} height={p.height} /></button>
          {big && <Viewer image={p} onClose={() => setBig(false)} />}
        </>
      );
    case "attachment":
      return p.kind === "image" ? <img class="att-pic" src={src(p.path)} alt={p.name} /> : <span class="att"><Icon name="file" size={14} />{p.name}</span>;
    case "error":
      return <div class="err" role="alert"><p class="selectable">{p.text}</p>{p.hint && <p>{p.hint}</p>}</div>;
  }
};

/** The answer that is read aloud now. */
const reading = signal<{ id: string; info: ImageInfo | null } | null>(null);
async function readAloud(id: string, text: string) {
  if (reading.value?.id === id) return hush();
  void act("stop_reading");
  reading.value = { id, info: null };
  // Code and tables make no sense out loud. The core takes the rest of the marks out.
  const plain = text.replace(/```[\s\S]*?(```|$)/g, "\n");
  try {
    const info = await call<ImageInfo>("read_aloud", { text: plain });
    if (reading.value?.id === id) reading.value = { id, info };
  } catch (e) {
    if (reading.value?.id === id) { reading.value = null; toast(String(e), true); }
  }
}
function hush() {
  if (reading.value && !reading.value.info) void act("stop_reading");
  reading.value = null;
}

const textOf = (m: Message) => m.parts.filter((p) => p.type === "text").map((p) => (p as { text: string }).text).join("\n\n");

/** How quick an answer was, in the words people use. */
function Pace({ m }: { m: Message }) {
  const s = m.stats;
  if (!settings.value?.look.speed || !s?.tokens) return null;
  const words = Math.round(s.speed * 0.75);
  return <span class="pace" title={`First word after ${s.first.toFixed(1)} s, ${s.tokens} tokens in ${s.seconds.toFixed(1)} s, ${s.speed.toFixed(1)} tokens a second`}>{words > 0 ? `${words} words a second` : `${s.seconds.toFixed(1)} s`}</span>;
}

/** Other ways to get this answer. */
function again(): (Item | null)[] {
  const o = overview.value!;
  const list = installed.value.filter((m) => m.roles.some((r) => r === "chat" || r === "code"));
  const strong = o.pair?.strong;
  return [
    { icon: "retry", label: "The same way", run: () => void retry() },
    list.length > 1 ? { icon: "scales", label: "Compare models", note: "Several answer, side by side", run: () => void retry("compare") } : null,
    ...list.sort((a, b) => Number(b.name === strong) - Number(a.name === strong) || b.size - a.size).slice(0, 9).map((m) => ({ icon: (m.id === "cloud" || m.id.startsWith("cloud:") ? "cloud" : "chat") as IconName, label: `With ${m.name}`, note: m.name === strong ? "Your strongest" : undefined, run: () => void retry(null, m.id) })),
  ];
}

const MessageView = memo(({ m, live, last, chat, arrives, working }: { m: Message; live: boolean; last: boolean; chat: string; arrives: boolean; working: boolean }) => {
  // Kept from when it came in, so it does not move a second time.
  const [arrived] = useState(arrives);
  const [change, setChange] = useState<string | null>(null);
  const text = textOf(m);
  const mine = m.role === "user";
  const voice = reading.value?.id === m.id ? reading.value : null;
  const undo = () =>
    confirm("Undo these changes?", `This puts ${m.changed.length === 1 ? "1 file" : `${m.changed.length} files`} back the way ${m.changed.length === 1 ? "it was" : "they were"} before this message, including edits you made to them since.`, "Undo changes", async () => {
      if ((await act<number>("undo", { chat, message: m.id })) === undefined) return;
      const c = current.value;
      if (c?.id === chat) current.value = { ...c, messages: c.messages.map((x) => (x.id === m.id ? { ...x, undone: true } : x)) };
      toast("Changes undone.");
    });
  const compared = m.parts.some((p) => p.type === "step" && p.job === "compare");
  if (change !== null) {
    const go = async () => { if (await edit(m.id, change)) setChange(null); };
    return (
      <form class="msg edit" onSubmit={(e) => { e.preventDefault(); void go(); }}>
        <textarea aria-label="Change your message" ref={(t) => { if (t && !t.dataset.seen) { t.dataset.seen = "1"; t.focus(); t.setSelectionRange(t.value.length, t.value.length); } }} rows={Math.min(12, Math.max(2, change.split("\n").length + Math.floor(change.length / 80)))} value={change} onInput={(e) => setChange(e.currentTarget.value)}
          onKeyDown={(e) => { if (e.key === "Escape") setChange(null); if (e.key === "Enter" && (e.ctrlKey || (!e.shiftKey && settings.value?.enterSends)) && !e.isComposing) { e.preventDefault(); void go(); } }} />
        <div class="acts"><small>What came after it is replaced.</small><span class="grow" /><Button small kind="quiet" onClick={() => setChange(null)}>Cancel</Button><Button small kind="primary" type="submit" disabled={!change.trim()}>Ask again</Button></div>
      </form>
    );
  }
  return (
    <article class={`msg ${m.role}${live ? " live" : ""}${arrived ? " arrives" : ""}${compared ? " compared" : ""}`} aria-label={mine ? "You" : m.model ?? "Answer"}>
      {m.parts.map((p, i) => <PartView key={i} p={p} live={live && i === m.parts.length - 1} chat={chat} message={m.id} />)}
      {voice?.info && <Sound key={voice.info.path} m={voice.info} start />}
      {mine && !working && (
        <footer class="mine">
          {text && <IconButton icon="copy" label="Copy" size={14} onClick={() => void copy(text)} />}
          <IconButton icon="pencil" label="Change and ask again" size={14} onClick={() => setChange(text)} />
        </footer>
      )}
      {!mine && !live && (
        <footer>
          {m.changed.length > 0 && (m.undone ? <span class="undone">Changes undone</span> : <Button small kind="quiet" icon="undo" onClick={undo}>Undo {m.changed.length} {m.changed.length === 1 ? "file" : "files"}</Button>)}
          {text && <IconButton icon="copy" label="Copy answer" size={15} onClick={() => void copy(text)} />}
          {text && <span class={voice ? "reads" : ""}><IconButton icon={voice ? "stop" : "speech"} label={voice ? "Stop reading" : "Read aloud"} size={15} onClick={() => void readAloud(m.id, text)} /></span>}
          {last && !working && <Menu icon="retry" label="Try again" items={again} />}
          {!working && <IconButton icon="fork" label="Go on from here in a new chat" size={15} onClick={() => void fork(m.id)} />}
          {m.model && <span class="by">{m.model}</span>}
          <Pace m={m} />
        </footer>
      )}
    </article>
  );
}, (a, b) => a.m === b.m && a.live === b.live && a.last === b.last && a.working === b.working);

const EFFORT: { value: Effort; label: string }[] = [{ value: "auto", label: "Auto effort" }, { value: "low", label: "Low effort" }, { value: "medium", label: "Medium effort" }, { value: "high", label: "High effort" }];
const ROUTES: { value: Route; label: string }[] = [{ value: "auto", label: "Auto" }, { value: "chat", label: "Chat" }, { value: "code", label: "Code" }, { value: "image", label: "Picture" }, { value: "video", label: "Video" }, { value: "speech", label: "Read aloud" }, { value: "team", label: "Team" }, { value: "connect", label: "Connector" }, { value: "compare", label: "Compare" }];

const IDEAS: { icon: "file" | "images" | "video" | "speech" | "chat"; title: string; text: string }[] = [
  { icon: "file", title: "Make a game", text: "Make a game where I land a small rocket on moving platforms. Fuel runs out, the wind picks up each level, and it keeps my best score." },
  { icon: "images", title: "Draw a picture", text: "Draw a night train crossing a stone viaduct in heavy snow, warm light in the windows, seen from the valley below." },
  { icon: "video", title: "Make a video", text: "Make a short video of paper boats drifting down a rainy street at dusk." },
  { icon: "speech", title: "Hear something", text: "Tell me a two-minute bedtime story about a lighthouse keeper's cat, out loud." },
  { icon: "chat", title: "Ask something", text: "Explain how a heat pump can put out more heat than the electricity it uses." },
];
/** Reads a picture from the clipboard so that the core can keep it. */
const base64 = (f: Blob) => new Promise<string>((ok, no) => {
  const r = new FileReader();
  r.onload = () => ok(String(r.result).split(",")[1] ?? "");
  r.onerror = () => no(r.error);
  r.readAsDataURL(f);
});
const PICTURE = /\.(png|jpe?g|webp|gif|bmp)$/i;

const hello = () => { const h = new Date().getHours(); return h < 5 ? "Still up?" : h < 12 ? "Good morning" : h < 18 ? "Good afternoon" : "Good evening"; };

function Composer() {
  const id = current.value?.id ?? "new";
  const [text, setText] = useState(drafts.get(id) ?? "");
  const [files, setFiles] = useState<string[]>([]);
  const box = useRef<HTMLTextAreaElement>(null);
  const working = busy.value.has(id);
  const waits = queue.value[id] ?? [];
  const now = status.value[id];
  const project = current.value ? current.value.project : pendingProject.value;
  const o = overview.value!;
  const s = o.settings;
  const [over, setOver] = useState(false);
  const [slash, setSlash] = useState(0);
  const add = (more: string[]) => setFiles((f) => {
    const next = [...f, ...more.filter((x) => !f.includes(x))];
    if (next.length > 8) toast("Up to 8 files fit into one message.");
    return next.slice(0, 8);
  });

  // Files dropped anywhere on the window end up here.
  useEffect(() => {
    let off: (() => void) | undefined;
    let gone = false;
    void getCurrentWebview().onDragDropEvent(({ payload: p }) => {
      if (p.type === "enter") setOver(p.paths.length > 0);
      else if (p.type === "leave") setOver(false);
      else if (p.type === "drop") {
        setOver(false);
        if (p.paths.length) { add(p.paths); box.current?.focus(); }
      }
    }).then((f) => (gone ? f() : (off = f)), () => {});
    return () => { gone = true; off?.(); };
  }, []);
  // The model loads and reads the chat while the message is still being written.
  const ready = useRef(0);
  const getReady = () => {
    if (!s.getReady || working || performance.now() - ready.current < 45_000) return;
    ready.current = performance.now();
    void call("get_ready", { chat: current.value?.id ?? null }).catch(() => {});
  };

  useEffect(() => {
    ready.current = 0;
    setText(drafts.get(id) ?? "");
    setFiles([]);
    box.current?.focus();
  }, [id]);
  useLayoutEffect(() => {
    const t = box.current!;
    t.style.height = "0";
    t.style.height = `${Math.min(t.scrollHeight, innerHeight * 0.4)}px`;
  }, [text]);
  useEffect(() => {
    const f = (e: Event) => { setText((e as CustomEvent<string>).detail); box.current?.focus(); };
    addEventListener("pl-draft", f);
    return () => removeEventListener("pl-draft", f);
  }, []);

  const change = (t: string) => { setText(t); drafts.set(id, t); setSlash(0); if (t.trim().length > 1) getReady(); };
  const paste = async (e: ClipboardEvent) => {
    const pics = [...(e.clipboardData?.files ?? [])].filter((f) => f.type.startsWith("image/"));
    // Office copies a picture beside the text it stands for. Then the text is meant.
    if (!pics.length || e.clipboardData?.getData("text/plain")) return;
    e.preventDefault();
    for (const f of pics) {
      const path = await act<string>("paste_image", { data: await base64(f), ext: f.type.split("/")[1] });
      if (path) add([path]);
    }
  };
  // A snip can be pasted wherever the focus is, as long as no other box is being written in.
  const pasting = useRef(paste);
  pasting.current = paste;
  useEffect(() => {
    const f = (e: ClipboardEvent) => {
      const t = e.target as HTMLElement | null;
      if (t?.closest?.("input, textarea, select, dialog") && t.id !== "composer") return;
      void pasting.current(e);
      box.current?.focus();
    };
    document.addEventListener("paste", f);
    return () => document.removeEventListener("paste", f);
  }, []);
  // Shortcuts, while the message is only a slash and a word.
  const asked = /^\/([\w-]*)$/.exec(text)?.[1].toLowerCase();
  const cuts = asked === undefined ? [] : s.shortcuts.filter((c) => c.name.startsWith(asked));
  const cut = cuts[Math.min(slash, cuts.length - 1)];
  const use = (t: string) => { change(t); setTimeout(() => { const b = box.current; if (b) { b.focus(); b.setSelectionRange(t.length, t.length); b.scrollTop = b.scrollHeight; } }, 0); };
  const go = async () => {
    if (!text.trim() && !files.length) return;
    const [t, f] = [text, files];
    change("");
    setFiles([]);
    if (working) return setQueue(id, [...waits, { text: t, files: f, route: route.value === "auto" ? null : route.value }]);
    if (!(await send(t, f, route.value === "auto" ? null : route.value))) { change(t); setFiles(f); }
  };
  const attach = async () => {
    const p = (await open({ multiple: true, title: "Attach files" })) as string[] | null;
    if (p) add(p);
  };
  const pick = route.value === "auto" || route.value === "compare" ? null : byId(route.value === "connect" ? o.inUse.conductor : route.value === "team" ? o.settings.teamLead ?? o.inUse.conductor : route.value === "chat" ? o.inUse.conductor : route.value === "code" ? o.inUse.coder : o.inUse[route.value]);

  return (
    <div class="composer-wrap">
      {working && <div class="status" role="status"><Working key={now?.doing ?? "read"} doing={now?.doing ?? "read"} /><span key={`${now?.doing}t`}>{now?.text || "Starting"}</span>{now && now.doing !== "wait" && <Seconds key={now.since} since={now.since} />}</div>}
      {waits.length > 0 && (
        <div class="queue" aria-label="Waiting messages">
          <p>{working ? "Sent when this answer is done" : "Waiting"}{!working && <Button small onClick={() => void sendNext(id)}>Send now</Button>}</p>
          <ol>{waits.map((q, i) => (
            <li key={`${i}${q.text}`}><button type="button" title="Edit" onClick={() => { setQueue(id, waits.filter((_, n) => n !== i)); change(text.trim() ? `${q.text}\n${text}` : q.text); setFiles([...new Set([...q.files, ...files])]); box.current?.focus(); }}>{q.text || q.files.map(base).join(", ")}</button><IconButton icon="x" label="Remove from the queue" size={13} onClick={() => setQueue(id, waits.filter((_, n) => n !== i))} /></li>
          ))}</ol>
        </div>
      )}
      {cuts.length > 0 && (
        <ul class="cuts" role="listbox" aria-label="Shortcuts">
          {cuts.map((c, i) => <li key={c.name}><button type="button" role="option" aria-selected={c === cut} class={c === cut ? "on" : ""} onPointerMove={() => i !== slash && setSlash(i)} onClick={() => use(c.text)}><b>/{c.name}</b><small>{c.text.trim()}</small></button></li>)}
          <li><button type="button" class="more" onClick={() => goTo("chat")}><small>Change these in Settings</small></button></li>
        </ul>
      )}
      {over && <div class="drop" aria-hidden="true"><Icon name="down" size={26} /><p>Drop it here to attach it</p></div>}
      <form class={`composer${over ? " over" : ""}`} onSubmit={(e) => { e.preventDefault(); void go(); }}>
        {files.length > 0 && (
          <div class="files">
            {files.map((f) => <span class={`att${PICTURE.test(f) && /[\\/]pasted[\\/]/.test(f) ? " pasted" : ""}`} key={f}>{PICTURE.test(f) && /[\\/]pasted[\\/]/.test(f) ? <img src={src(f)} alt="" /> : <Icon name={PICTURE.test(f) ? "images" : "file"} size={14} />}{base(f)}<IconButton icon="x" label={`Remove ${base(f)}`} size={12} onClick={() => setFiles(files.filter((x) => x !== f))} /></span>)}
          </div>
        )}
        <textarea id="composer" ref={box} rows={1} value={text} aria-label="Message" placeholder={project ? `Ask about ${base(project)}, or say what to change` : "Ask for anything: an answer, a game, a picture, a video, a voice"}
          onInput={(e) => change(e.currentTarget.value)}
          onKeyDown={(e) => {
            if (cut) {
              if (e.key === "ArrowDown" || e.key === "ArrowUp") { e.preventDefault(); return setSlash((Math.min(slash, cuts.length - 1) + (e.key === "ArrowDown" ? 1 : -1) + cuts.length) % cuts.length); }
              if ((e.key === "Enter" && !e.shiftKey) || e.key === "Tab") { e.preventDefault(); return use(cut.text); }
              if (e.key === "Escape") { e.preventDefault(); return change(""); }
            }
            // The last message comes back with the arrow, as in a terminal.
            if (e.key === "ArrowUp" && !text) {
              const last = current.value?.messages.filter((m) => m.role === "user").at(-1);
              if (last) { e.preventDefault(); use(textOf(last)); }
            }
            if (e.key === "Enter" && !e.isComposing && !e.shiftKey && (s.enterSends || e.ctrlKey || e.metaKey)) { e.preventDefault(); void go(); }
          }} />
        <div class="composer-bar">
          <select aria-label="Who answers" title="Auto sends your message to the right model. Team has one model split the job between several. Connector uses the web browser or a service you connected. Compare lets several models answer." value={route.value} onChange={(e) => (route.value = e.currentTarget.value as Route)}>{ROUTES.map((r) => <option value={r.value}>{r.label}</option>)}</select>
          <select aria-label="Effort" title="How long it may think before it answers. More effort is slower and helps with hard questions. Models that cannot think ignore it." value={o.settings.thinking} onChange={(e) => void saveSettings({ thinking: e.currentTarget.value as Effort })}>{EFFORT.map((r) => <option value={r.value}>{r.label}</option>)}</select>
          {o.settings.ownModels.length > 0 && <select aria-label="Chat with" title="Your own models. Make and change them on the Models page." value={o.settings.own ?? ""} onChange={(e) => void saveSettings({ own: e.currentTarget.value || null })}><option value="">Lumus</option>{o.settings.ownModels.map((m) => <option value={m.id}>{m.name}</option>)}</select>}
          <Mic disabled={working} onText={(t) => { const now = box.current?.value ?? ""; change(now.trim() ? `${now.trimEnd()} ${t}` : t); box.current?.focus(); }} />
          <IconButton icon="clip" label="Attach files" onClick={() => void attach()} />
          <button type="button" class={`folder${project ? " on" : ""}`} onClick={() => void attachProject()} title={project ?? "Choose a folder to work in"} disabled={working}>
            <Icon name="folder" size={16} /><span>{project ? base(project) : "Open folder"}</span>
          </button>
          <span class="pick">{pick?.name}</span>
          {working && <button type="button" class="go stop" aria-label="Stop" title="Stop" onClick={() => void act("stop", { chat: id })}><Icon name="stop" /></button>}
          {working ? (text.trim() || files.length > 0) && (
            <button type="submit" class="go" aria-label="Add to the queue" title="Send when this answer is done (Enter)"><Icon name="send" /></button>
          ) : (
            <button type="submit" class="go" aria-label="Send" title={s.enterSends ? "Send (Enter)" : "Send (Ctrl+Enter)"} disabled={!text.trim() && !files.length}><Icon name="send" /></button>
          )}
        </div>
      </form>
    </div>
  );
}

export function ChatPage() {
  const c = current.value;
  const list = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const [away, setAway] = useState(false);
  const down = () => { const l = list.current; if (l) l.scrollTop = l.scrollHeight; };
  // What was there when the chat was opened stays still. Only what comes after moves in.
  const talk = useRef<HTMLElement>(null);
  const seen = useRef({ id: c?.id, n: c?.messages.length ?? 0 });
  let from: number | undefined;
  if (seen.current.id !== c?.id) {
    const begun = !seen.current.id && c && c.messages.length <= 2;
    if (!seen.current.id !== !c?.id) from = talk.current?.querySelector(".composer-wrap")?.getBoundingClientRect().top;
    seen.current = { id: c?.id, n: begun ? 0 : c?.messages.length ?? 0 };
  }
  // The message box travels between the middle of a new chat and the foot of a running one.
  useLayoutEffect(() => glide(talk.current?.querySelector(".composer-wrap"), from), [!c]);
  useLayoutEffect(() => { stick.current = true; down(); }, [c?.id]);
  useLayoutEffect(() => { if (stick.current) down(); });
  const project = c ? c.project : pendingProject.value;
  const working = !!c && busy.value.has(c.id);
  const none = installed.value.length === 0;
  const lamp = !!overview.value?.settings.look.lamp;
  // Read aloud what was just finished, if that is wanted.
  useEffect(() => {
    const m = done.value;
    if (!m) return;
    done.value = null;
    const t = textOf(m);
    if (t && c?.messages.some((x) => x.id === m.id)) void readAloud(m.id, t);
  }, [done.value]);
  useEffect(() => hush, [c?.id]);

  return (
    <div class={`chat${project && panelOpen.value ? " with-panel" : ""}`}>
      <section ref={talk} class={`talk${c ? "" : " fresh"}`}>
        {!c && lamp && <div class="big-lamp"><Lamp cord={92} size={104} on works={false} beam chain={false} /></div>}
        {c && (
          <header class="bar">
            <h1>{c.title}</h1>
            <Menu icon="dots" label="More for this chat" size={17} items={() => [
              { icon: "down", label: "Save as a file", run: () => void exportChat(c) },
              { icon: "copy", label: "Copy everything", run: () => void copy(c.messages.map((m) => `${m.role === "user" ? "You" : m.model ?? "Lumus"}:\n${textOf(m)}`).join("\n\n")) },
              { icon: "trash", label: "Delete", bad: true, run: () => removeChat(c) },
            ]} />
            {project && <IconButton icon="panel" label={panelOpen.value ? "Hide project" : "Show project"} aria-pressed={panelOpen.value} onClick={() => (panelOpen.value = !panelOpen.value)} />}
          </header>
        )}
        <div class="list" ref={list} onScroll={(e) => {
          const l = e.currentTarget;
          stick.current = l.scrollHeight - l.scrollTop - l.clientHeight < 60;
          setAway(!stick.current);
        }}>
          {c ? (
            <div class={`col${seen.current.n ? " opens" : ""}`} key={c.id}>{c.messages.map((m, i) => <MessageView key={m.id} m={m} chat={c.id} arrives={i >= seen.current.n} last={i === c.messages.length - 1} working={working} live={working && i === c.messages.length - 1 && m.role === "assistant"} />)}</div>
          ) : (
            <div class="col" key="hello"><h1>{!lamp && <Mark size={40} />}{hello()}</h1></div>
          )}
        </div>
        {away && <button type="button" class="to-end" onClick={() => list.current?.scrollTo({ top: list.current.scrollHeight, behavior: "smooth" })} aria-label="Go to the newest message"><Icon name="down" size={16} /></button>}
        <Composer />
        {!c && (
          <div class="ideas">
            {none ? <Button onClick={() => (page.value = "models")}>{activeDownloads.value.length ? "Your models are still downloading" : "No models yet. Choose some, or just ask"}</Button>
              : IDEAS.map((i) => <Button small icon={i.icon} onClick={() => { route.value = "auto"; dispatchEvent(new CustomEvent("pl-draft", { detail: i.text })); }}>{i.title}</Button>)}
          </div>
        )}
      </section>
      {project && panelOpen.value && <ProjectPanel path={project} working={working} />}
    </div>
  );
}
