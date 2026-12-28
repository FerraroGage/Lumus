import { KAGGLE, NOTEBOOK } from "../notebook";
import { render } from "preact";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "preact/hooks";
import { batch, computed, effect, signal } from "@preact/signals";
import "../style.css";
import "./mobile.css";
import { Icon, Mark, type IconName } from "../icons";
import { render as markdown } from "../markdown";
import { cancel, follow, halt, hearNear, info, messages, onMoved, parseLink, Refused, start, type Said } from "./client";
import * as hub from "./hub";
import * as rank from "../rank";
import * as local from "./local";
import * as profiles from "./profiles";
import { chats as load, drop, keep, newId, save, saved, type Chat } from "./store";

type View = "talk" | "models" | "pictures" | "settings" | "profiles";
const conn = signal(saved());
const up = signal<"yes" | "no" | "looking">("looking");
const chats = signal<Chat[]>([]);
const current = signal<Chat | null>(null);
const drawer = signal(false);
const view = signal<View>("talk");
const linking = signal<string | null>(null);
const note = signal("");
/** Running answers by chat. */
const running = signal<Record<string, AbortController>>({});
/** What a model on the phone is doing before its first words, by chat. */
const steps = signal<Record<string, string>>({});
const think = signal(localStorage.getItem("think") === "1");
const drawing = signal(false);
const reading = signal<string | null>(null);
const rules = signal(localStorage.getItem("rules") ?? "");
const mobileData = signal(localStorage.getItem("mobile-data") === "1");
const graphics = signal(localStorage.getItem("graphics") !== "0");
/** Goes on to the chat by itself once the first model is there. */
const started = signal(false);

/** Who answers: a model here, the borrowed graphics card, or nobody yet. */
const who = computed(() => {
  const here = local.using("chat");
  const far = conn.value;
  if (far && (local.chosen.value.chat === "far" || (!local.chosen.value.chat && far) || !here)) {
    const m = far.info.models?.find((x) => x.id === far.model);
    return { far, name: m?.name ?? far.info.model, sees: m?.vision ?? far.info.vision, thinks: true };
  }
  return here ? { here, name: here.name, sees: !!here.sees, thinks: !!here.thinks } : null;
});
const painter = computed(() => local.using("picture"));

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
    if (conn.value?.link.key !== c.link.key) return;
    conn.value = { ...conn.value, info: i };
    save(conn.value);
    up.value = "yes";
  } catch {
    if (conn.value?.link.key === c.link.key) up.value = "no";
  }
}
// The PC is somewhere else now, for example after its router gave it another address.
onMoved((link) => {
  if (conn.value?.link.key !== link.key) return;
  conn.value = { ...conn.value, link };
  save(conn.value);
});
const forgetFar = () => { save(null); conn.value = null; };
const farName = () => { const p = conn.value?.link.pc; return p ? p.name || "Your PC" : "The GPU"; };

function put(c: Chat, store = true) {
  batch(() => {
    chats.value = [c, ...chats.value.filter((x) => x.id !== c.id)].sort((a, b) => b.updated - a.updated);
    if (current.value?.id === c.id) current.value = c;
  });
  if (store) void keep(c).catch(() => tell("This chat could not be saved. The phone may be full."));
}

const PARTS = { wake: "Waking the model. The first time takes longer", read: "Reading", load: "Getting the paints ready", draw: "Drawing", finish: "Finishing", tune: "Timing" };

/** Collects the answer to the last message of a chat. */
async function collect(c: Chat, first: boolean) {
  if (!c.job || running.value[c.id]) return;
  const on = c.on ?? "far";
  const g = conn.value;
  const m = local.all.value.find((x) => x.id === on);
  if (on === "far" ? !g : !m || !local.able) return;
  const stop = new AbortController();
  running.value = { ...running.value, [c.id]: stop };
  const job = c.job;
  const asked = c.messages;
  let last: Said = { role: "assistant", text: "", thinking: "" };
  const now = () => chats.value.find((x) => x.id === c.id);
  const show = (text: string, thinking: string) => {
    last = { role: "assistant", text, thinking };
    const n = now();
    if (n) put({ ...n, messages: [...asked, last] }, false);
  };
  const hear = (e: local.Event) => {
    if (e.type === "text") show(e.text, e.thinking);
    if (e.type === "step") steps.value = { ...steps.value, [c.id]: PARTS[e.part] + (e.part === "draw" && e.of! > 1 ? `, step ${e.step} of ${e.of}` : "") };
  };
  let problem = "";
  try {
    if (!m) {
      if (first) await start(g!.link, job, { ...(g!.model ? { model: g!.model } : {}), messages: messages(asked, g!.info, rules.value, profiles.of(c.as)), chat_template_kwargs: { enable_thinking: think.value } }, stop.signal);
      const r = await follow(g!.link, job, show, stop.signal);
      last = { role: "assistant", text: r.text, thinking: r.thinking };
      if (r.cut) problem = "The answer got too long and was cut off.";
      up.value = "yes";
    } else if (m.job === "picture") {
      const what = asked.at(-1)!.text;
      const prompt = local.wish(what) ?? what;
      const r = await (first ? local.draw(job, m, prompt, hear, stop.signal) : local.again(job, hear, stop.signal));
      if (r.made) last = { role: "assistant", text: prompt, made: r.made };
    } else {
      const r = await (first ? local.say(job, m, asked, profiles.of(c.as), rules.value, think.value, hear, stop.signal) : local.again(job, hear, stop.signal));
      if (r.text || r.thinking) last = { role: "assistant", text: r.text ?? "", thinking: r.thinking };
      if (r.speed) local.measured(m.id, r.speed);
      if (r.chip && r.wait) local.ran(m.id, r.chip, r.wait);
      if (r.cut) problem = "The answer got too long and was cut off.";
    }
  } catch (e) {
    if (!stop.signal.aborted) problem = e instanceof Refused || e instanceof local.Trouble ? e.message : "The answer could not be read.";
  }
  if (!m) cancel(g!.link, job);
  const { [c.id]: _gone, ...rest } = running.value;
  const { [c.id]: _step, ...left } = steps.value;
  batch(() => { running.value = rest; steps.value = left; });
  const n = now();
  if (!n) {
    if (last.made) local.phone!.forget(last.made);
    return;
  }
  put({ ...n, job: undefined, updated: Date.now(), messages: last.text || last.thinking ? [...asked, last] : asked });
  if (problem) {
    tell(problem);
    if (!m) void look();
  }
}

/** Who should answer this message, or null when a model is missing. */
function hand(text: string, image?: string): string | null {
  const draw = !image && text.trim() && (drawing.value || local.wish(text));
  if (draw && painter.value) return painter.value.id;
  if (draw && local.able) {
    tell("Drawing needs a picture model. Pick one here.");
    view.value = "models";
    return null;
  }
  if (who.value) return who.value.here?.id ?? "far";
  tell("Talking needs a chat model. Pick one here.");
  view.value = "models";
  return null;
}

/** False when nothing could be sent and the words should stay in the box. */
function send(text: string, image?: string): boolean {
  const on = hand(text, image);
  if (!on) return false;
  const old = current.value;
  const c: Chat = {
    id: old?.id ?? newId(),
    title: old?.title ?? (text.trim().split("\n")[0].slice(0, 48) || "Picture"),
    updated: Date.now(),
    as: old ? old.as : profiles.active().id,
    messages: [...(old?.messages ?? []), { role: "user", text: text.trim(), image }],
    job: newId(),
    on,
  };
  current.value = c;
  put(c);
  void collect(c, true);
  return true;
}
function again(c: Chat) {
  const messages = [...c.messages];
  const old = messages.at(-1)?.made;
  while (messages.at(-1)?.role === "assistant") messages.pop();
  const m = messages.at(-1);
  if (!m) return;
  const on = old && painter.value ? painter.value.id : hand(m.text, m.image);
  if (!on) return;
  if (old) local.phone!.forget(old);
  const n = { ...c, messages, job: newId(), on };
  put(n);
  void collect(n, true);
}
function remove(c: Chat) {
  running.value[c.id]?.abort();
  for (const m of c.messages) if (m.made) local.phone?.forget(m.made);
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
        view.value = "talk";
      });
      save(conn.value);
      local.choose("chat", "far");
      tell(link.pc ? `Connected to ${link.pc.name || "your PC"}.` : `Connected to ${i.model}.`);
      onDone?.();
    } catch (e) {
      setErr(e instanceof Refused ? e.message : "This did not work. Try again.");
    }
    setWait(false);
  };
  // The link was copied in the browser, so it is there when this page is looked at again.
  useEffect(() => {
    let tried = window.LumusPhone?.paste() ?? "";
    const back = () => {
      const t = document.hasFocus() ? window.LumusPhone?.paste() ?? "" : "";
      if (!t || t === tried) return;
      tried = t;
      setText(t);
      void go(t);
    };
    window.addEventListener("focus", back);
    return () => window.removeEventListener("focus", back);
  }, []);
  const paste = () => {
    const t = window.LumusPhone?.paste() ?? "";
    if (!t) return setErr("There is no Lumus link on the clipboard. Copy it on the other side first.");
    setText(t);
    void go(t);
  };
  // What the scanner saw. It was opened for this, so nothing more is asked.
  useEffect(() => {
    const hear = (e: local.Event) => {
      if (e.type !== "scanned") return;
      if (e.error) return setErr(e.error);
      setText(e.text ?? "");
      void go(e.text ?? "");
    };
    local.others.add(hear);
    return () => void local.others.delete(hear);
  }, []);
  const [cloud, setCloud] = useState(false);
  let offered: string | null = null;
  try { const p = parseLink(given).pc; if (p) offered = p.name || "your PC"; } catch { /* nothing was given */ }
  if (offered && !wait && !err) {
    return (
      <div class="connect-phone">
        <Mark size={84} lit />
        <h1>Connect to {offered}?</h1>
        <p>The models on that PC then answer here. What you write goes there.</p>
        <button type="button" class="btn primary big" onClick={() => void go(given)}>Connect</button>
        {onDone && <button type="button" class="btn quiet" onClick={onDone}>Cancel</button>}
      </div>
    );
  }
  return (
    <div class="connect-phone">
      <Mark size={84} lit={wait} />
      {!cloud ? (
        <>
          <h1>Connect your PC</h1>
          <p>Chat here with the models on your PC. Scan once, and it stays connected.</p>
          <ol>
            <li>Open Lumus on your PC, then Connectors.</li>
            <li>Press Connect a phone there. A code shows up.</li>
            <li>Scan it here, in the same Wi-Fi.</li>
          </ol>
          {window.LumusPhone?.scan ? <button type="button" class="btn primary big" disabled={wait} onClick={() => { setErr(""); window.LumusPhone!.scan!(); }}>{wait ? "Connecting" : "Scan the code"}</button> : <p class="hint">Point the camera of your phone at the code.</p>}
        </>
      ) : (
        <>
          <h1>Borrow a graphics card</h1>
          <p>Lumus can also chat with a bigger model that runs on Google Colab, for free.</p>
          <ol>
            <li>Open Google Colab and sign in.</li>
            <li>Press the play button and wait a few minutes.</li>
            <li>Press Copy the link and come back. Lumus connects by itself.</li>
          </ol>
          <a class="btn primary big" href={NOTEBOOK}>Open Google Colab</a>
        </>
      )}
      {err && <p class="err" role="alert">{err}</p>}
      <div class="ways">
        <button type="button" class="btn" onClick={() => { setErr(""); setCloud(!cloud); }}>{cloud ? "Connect your PC" : "Use Google Colab instead"}</button>
        {window.LumusPhone && <button type="button" class="btn" disabled={wait} onClick={paste}>Paste a link</button>}
      </div>
      <form onSubmit={(e) => { e.preventDefault(); void go(text); }}>
        <input aria-label="Link" placeholder="lumus://connect?..." autocomplete="off" autocapitalize="off" spellcheck={false} value={text} onInput={(e) => setText(e.currentTarget.value)} />
        <button type="submit" class="btn" disabled={wait || !text.trim()}>Connect</button>
      </form>
      {cloud && <p class="hint">It stops after 30 minutes without a question, to save your free hours. <a href={KAGGLE}>Kaggle</a> works too: there, first choose GPU T4 x2 and turn on Internet under Settings. What you type goes to that computer through a Cloudflare tunnel. Google limits using Colab from other apps, above all on its free plan, and can stop it or restrict your account. <a href="https://research.google.com/colaboratory/faq.html">Read the rules</a> first.</p>}
      {onDone && <button type="button" class="btn quiet" onClick={onDone}>Cancel</button>}
    </div>
  );
}

const FIT = { great: "Runs well", slow: "Runs slowly", no: "Too big for this phone" };
const WHY: Record<string, string> = { space: "The phone is full.", damaged: "The download was damaged.", network: "The download stopped.", stopped: "The download was stopped." };

/** Gets models, after a look at the space they need. */
function fetchAll(all: local.Model[]) {
  const need = all.reduce((n, m) => n + local.room(m), 0);
  if (need > local.shelf.value.free) return tell(`This needs ${local.gb(need)} of free space. The phone has ${local.gb(local.shelf.value.free)}.`);
  for (const m of all) local.get(m, mobileData.value);
}

function Progress({ m }: { m: local.Model }) {
  const c = local.coming(m);
  if (!c) return null;
  if (c.state === "failed") return <p class="err" role="alert">{WHY[c.why ?? ""] ?? WHY.network} <button type="button" class="linklike" onClick={() => { local.drop(m); fetchAll([m]); }}>Try again</button></p>;
  const text = c.state === "checking" ? "Checking the file" : c.state === "wifi" ? "Waiting for Wi-Fi" : c.state === "waiting" ? "Waiting" : `${local.gb(c.done)} of ${local.gb(c.total)}`;
  return (
    <div class="progress">
      <div class="track" role="progressbar" aria-label={m.name} aria-valuenow={Math.round((c.done / c.total) * 100)}><i style={{ transform: `scaleX(${c.done / c.total})` }} /></div>
      <small>{text}</small>
    </div>
  );
}

function Device() {
  const s = local.specs!;
  return (
    <section class="device" aria-label="This phone">
      <h2>{s.name}</h2>
      <dl>
        <dt>Memory</dt><dd>{local.ramOf(s)} GB</dd>
        <dt>Chip</dt><dd>{s.chip || "Unknown"}, {s.cores} cores{s.mhz ? ` up to ${(s.mhz / 1000).toFixed(1)} GHz` : ""}</dd>
        {s.graphics && <><dt>Graphics</dt><dd>{s.graphics}</dd></>}
        <dt>Free space</dt><dd>{local.gb(local.shelf.value.free)}</dd>
        <dt>System</dt><dd>Android {s.android}</dd>
      </dl>
    </section>
  );
}

const DataSwitch = () => (
  <label class="tick-phone"><input type="checkbox" checked={mobileData.value} onChange={(e) => { mobileData.value = e.currentTarget.checked; localStorage.setItem("mobile-data", mobileData.value ? "1" : "0"); }} />Download over mobile data too</label>
);

/** The first screen: what the phone can do and one button to get it. */
function Welcome() {
  const best = local.advise(local.specs!);
  const busy = best.some((m) => local.coming(m));
  return (
    <div class="connect-phone">
      <Mark size={84} lit={busy} />
      <h1>AI on your phone</h1>
      <p>Lumus runs models on the phone itself. After one download they work without the internet, and what you write stays here.</p>
      <Device />
      {best.length ? (
        <>
          <p>{busy ? "On its way. You can leave the app in the meantime." : "These fit this phone best:"}</p>
          <ul class="picks">{best.map((m) => <li key={m.id}><Icon name={m.job === "chat" ? "chat" : "brush"} /><div><b>{m.name}</b><small>{m.job === "chat" ? "Chat" : "Pictures"}, {local.gb(local.size(m))}{local.fit(m, local.specs!) === "slow" ? ", slow here" : ""}</small><Progress m={m} /></div></li>)}</ul>
          {!busy && <><button type="button" class="btn primary big" onClick={() => { started.value = true; fetchAll(best); }}>Download {local.gb(best.reduce((n, m) => n + local.size(m), 0))}</button><DataSwitch /></>}
        </>
      ) : <p class="err">This phone has too little memory for a model of its own, or an old kind of chip. Your PC or a borrowed graphics card can still do the work.</p>}
      <div class="ways">
        <button type="button" class="btn" onClick={() => (view.value = "models")}>All models</button>
        <button type="button" class="btn" onClick={() => (linking.value = "")}>Connect my PC</button>
      </div>
    </div>
  );
}

const Page = ({ title, children }: { title: string; children: preact.ComponentChildren }) => (
  <div class="talk-phone">
    <header class="top"><Button icon="menu" label="Menu" onClick={() => (drawer.value = true)} /><div><b>{title}</b></div><Button icon="x" label="Close" onClick={() => (view.value = "talk")} /></header>
    <div class="page-phone">{children}</div>
  </div>
);

const CHIPS: Record<local.Chip, string> = { processor: "processor", graphics: "graphics chip", ai: "AI chip" };
const hunting = signal(false);
/** How the lists of models are sorted. */
const order = signal<rank.Order>(((o) => (o && o in rank.ORDERS && o !== "downloads" ? o as rank.Order : "best"))(localStorage.getItem("order")));
const HERE: rank.Order[] = ["best", "speed", "quality", "both", "dense", "light", "size", "memory"];
const THERE: rank.Order[] = ["downloads", "speed", "quality", "both", "dense", "light", "size"];
const Sort = ({ value, all, onChange }: { value: rank.Order; all: rank.Order[]; onChange: (o: rank.Order) => void }) => (
  <label class="field"><b>Sort by</b>
    <select value={value} onChange={(e) => onChange(e.currentTarget.value as rank.Order)}>{all.map((o) => <option key={o} value={o}>{rank.ORDERS[o].name}</option>)}</select>
    {value !== "best" && <small class="hint">{rank.ORDERS[value].about}{value === "size" || value === "memory" || value === "downloads" ? "" : ` ${rank.ESTIMATED}`}</small>}
  </label>
);
const traits = (m: local.Model): rank.Traits => ({
  kind: m.job === "chat" ? 0 : 1, size: local.size(m), params: rank.billions(m.name) ?? rank.billions(m.files[0].path), quality: m.quality, speed: m.job === "chat" ? local.speeds.value[m.id] : undefined,
  steps: m.steps, uncensored: hub.uncensored(m.id), fit: local.fit(m, local.specs!), memory: m.least,
});
/** The guesses that a list was sorted by. */
function Guess({ t, all }: { t: rank.Traits; all: rank.Traits[] }) {
  const q = rank.quality(t), rate = rank.pace(all), s = !t.speed && t.kind === 0 && rate ? rank.speed(t, rate) : null;
  const text = [q !== null && `quality about ${q} of 100`, s && `about ${s < 10 ? s.toFixed(1) : Math.round(s)} words a second`].filter(Boolean).join(", ");
  return text ? <small>{`Estimate: ${text}`}</small> : null;
}
/** Whether the search looks for models that refuse less. */
const free = signal(localStorage.getItem("uncensored") === "1");
/** The model that is being timed, and how far that is. */
const timing = signal<{ id: string; text: string; stop: AbortController } | null>(null);

async function quicken(m: local.Model) {
  if (timing.value || Object.keys(running.value).length) return tell("Wait until the model is done with its answer.");
  const stop = new AbortController();
  timing.value = { id: m.id, text: "Getting ready", stop };
  try {
    const r = await local.tune(m, (e) => { if (e.type === "step" && e.part === "tune") timing.value = { id: m.id, text: `Trying way ${e.step} of ${e.of}`, stop }; }, stop.signal);
    if (!stop.signal.aborted && r.chip) {
      if (r.speed) local.measured(m.id, r.speed);
      local.ran(m.id, r.chip, r.wait ?? 0);
      tell(`${m.name} is quickest on the ${CHIPS[r.chip]}${r.chip === "processor" ? ` with ${r.cores} cores` : ""}. Lumus uses that from now on.`);
    }
  } catch (e) {
    if (!stop.signal.aborted) tell(e instanceof local.Trouble ? e.message : "The model could not be timed.");
  }
  timing.value = null;
}

/** Looks for chat models on Hugging Face, or opens one from a link. */
function Hunt() {
  const [words, setWords] = useState("");
  const [asked, setAsked] = useState("");
  const [list, setList] = useState<hub.Hit[]>([]);
  const [only, setOnly] = useState<"quick" | "all" | "sees">("quick");
  const [by, setBy] = useState<rank.Order>("downloads");
  const [shown, setShown] = useState(20);
  const [wait, setWait] = useState(true);
  const [err, setErr] = useState("");
  const [one, setOne] = useState<{ name: string; files: local.Model[] } | null>(null);
  const stop = useRef<AbortController | null>(null);
  const run = async (f: (s: AbortSignal) => Promise<void>) => {
    stop.current?.abort();
    const mine = (stop.current = new AbortController());
    setErr(""); setWait(true);
    try {
      await f(mine.signal);
    } catch (e) {
      if (!mine.signal.aborted) setErr(e instanceof hub.Refused ? e.message : "Hugging Face sent something that Lumus could not read.");
    }
    if (!mine.signal.aborted) setWait(false);
  };
  const look = (w: string) => run(async (s) => {
    setOne(null); setList([]); setAsked(w); setShown(20);
    const l = await hub.search(w, free.value, s);
    if (!s.aborted) setList(l);
  });
  const instead = (l: hub.Hit[], w: string) => { setOne(null); setAsked(w); setShown(20); setOnly("all"); setList(l); };
  const open = (repo: string, path?: string) => run(async (s) => {
    setOne({ name: repo, files: [] });
    try {
      const files = await hub.open(repo, path);
      if (!s.aborted) setOne({ name: repo, files });
    } catch (e) {
      if (s.aborted || !(e instanceof hub.Refused) || !e.instead) throw e;
      const l = await hub.search(e.instead, false, s);
      if (s.aborted) return;
      instead(l, e.instead);
      setErr(`${e.message}${l.length ? " These versions do run here." : ""}`);
    }
  });
  const go = (text: string) => {
    const p = hub.pointed(text);
    if (p) void open(p.repo, p.path);
    else if (/https?:|\.(co|com)\//i.test(text)) { stop.current?.abort(); setOne(null); setWait(false); setErr("That is not a link to a model on Hugging Face."); }
    else { if (text.trim()) setOnly("all"); void look(text); }
  };
  useEffect(() => { void look(""); return () => stop.current?.abort(); }, []);
  const trait = (h: hub.Hit): rank.Traits => ({ kind: 0, size: null, params: h.size, uncensored: h.free, downloads: h.loads });
  const timed = local.mine.value.map(traits);
  const fits = rank.sort(list.filter((h) => (only === "quick" ? h.size !== null && h.size <= hub.QUICK : only === "sees" ? h.sees : true)), by, trait, rank.pace(timed) ?? undefined);
  return (
    <div class="talk-phone over" role="dialog" aria-label="Find a model">
      <header class="top"><Button icon="x" label="Close" onClick={() => (hunting.value = false)} /><div><b>Find a model</b></div><span class="round" /></header>
      <div class="page-phone">
        <form class="key-phone" onSubmit={(e) => { e.preventDefault(); go(words); }}>
          <input type="text" aria-label="Search, or paste a Hugging Face link" placeholder="Search, or paste a link" autocapitalize="off" autocorrect="off" spellcheck={false} value={words} onInput={(e) => setWords(e.currentTarget.value)} />
          <button type="submit" class="btn">{hub.pointed(words) ? "Open" : "Search"}</button>
        </form>
        {err && <p class="err" role="alert">{err}</p>}
        <label class="tick-phone"><input type="checkbox" checked={free.value} onChange={(e) => { free.value = e.currentTarget.checked; localStorage.setItem("uncensored", free.value ? "1" : "0"); setOnly(free.value ? "all" : "quick"); void look(hub.pointed(words) ? "" : words); }} />Uncensored models</label>
        {free.value && <p class="hint">People have changed these so that they refuse less. They also make more mistakes and can say harmful things. You are responsible for what you do with them.</p>}
        {one ? (
          <>
            <div class="ways"><button type="button" class="btn small" onClick={() => { setOne(null); setErr(""); if (!list.length) void look(asked); }}>Back to the list</button></div>
            <h2>{one.name}</h2>
            {one.files.length > 1 && <p>The first one suits this phone best. Smaller files are quicker and make more mistakes.</p>}
            {one.files.slice(0, 8).map((m) => <Card key={m.id} m={m} />)}
            {one.files.length > 0 && <p class="hint">Lumus has not tried this model. Its makers are responsible for what it says. <a href={`https://huggingface.co/${one.name}`}>Read about it</a></p>}
          </>
        ) : (
          <>
            <div class="ways">{([["quick", "Quick ones"], ["all", "All"], ["sees", "See pictures"]] as const).map(([k, t]) => <button type="button" class={`btn small${only === k ? " primary" : ""}`} aria-pressed={only === k} key={k} onClick={() => { setOnly(k); setShown(20); }}>{t}</button>)}</div>
            <Sort value={by} all={THERE} onChange={(o) => { setBy(o); setShown(20); }} />
            {fits.slice(0, shown).map((h) => (
              <article class="model-phone model-found" key={h.repo}>
                <div><b>{h.name}</b><small>{hub.about(h)}</small>{by !== "downloads" && by !== "size" && <Guess t={trait(h)} all={timed} />}</div>
                <button type="button" class="btn small" aria-label={`Open ${h.name}`} onClick={() => void open(h.repo)}>Open</button>
              </article>
            ))}
            {!wait && !err && !fits.length && <p>{list.length ? "None of these fit. Try All." : "Nothing found that runs on a phone. Try another word."}</p>}
            {fits.length > shown && <button type="button" class="btn small" onClick={() => setShown(shown + 20)}>More models</button>}
          </>
        )}
        {wait && <p class="hint" role="status">Looking on Hugging Face</p>}
        {!one && <p class="hint">Only models in the .litertlm format run on a phone, and only those that fit in the memory of this one are listed.</p>}
      </div>
    </div>
  );
}

function Card({ m }: { m: local.Model }) {
  const fit = local.fit(m, local.specs!);
  const have = local.have(m), on = local.coming(m), speed = local.speeds.value[m.id], ran = local.runs.value[m.id];
  const used = have && (m.job === "chat" ? who.value?.here === m : painter.value === m);
  return (
    <article class={`model-phone${used ? " on" : ""}`}>
      <header><b>{m.name}</b><span class={`rate ${fit}`}>{speed ? `${speed} words a second` : FIT[fit]}</span></header>
      <p>{m.text}</p>
      <small>{m.maker}, {local.gb(local.size(m))}, {m.license}{m.sees ? ", sees pictures" : ""}{hub.uncensored(m.id) ? ", uncensored" : ""}</small>
      {have && ran && <small>Last time on the {CHIPS[ran.chip]}, first word after {ran.wait} s</small>}
      {order.value !== "best" && order.value !== "size" && order.value !== "memory" && <Guess t={traits(m)} all={local.mine.value.map(traits)} />}
      {order.value === "memory" && <small>Needs a phone with {m.least} GB of memory, better {m.well} GB</small>}
      <Progress m={m} />
      <div class="ways">
        {have && (used ? <span class="used"><Icon name="check" />In use</span> : <button type="button" class="btn small" onClick={() => local.choose(m.job, m.id)}>Use</button>)}
        {!have && !on && fit !== "no" && <button type="button" class="btn small primary" onClick={() => fetchAll([m])}>Download</button>}
        {on && on.state !== "failed" && <button type="button" class="btn small" onClick={() => local.drop(m)}>Stop</button>}
        {have && m.job === "chat" && !m.ai && (timing.value?.id === m.id
          ? <button type="button" class="btn small" onClick={() => timing.value?.stop.abort()}>{timing.value.text}. Stop</button>
          : <button type="button" class="btn small" disabled={!!timing.value} onClick={() => void quicken(m)}>Optimize</button>)}
        {have && <button type="button" class="btn small quiet" onClick={() => confirm(`Delete ${m.name} from this phone?`) && (local.phone!.run(JSON.stringify({ do: "free" })), local.drop(m))}>Delete</button>}
      </div>
    </article>
  );
}

function Models() {
  const list = (f: (m: local.Model) => boolean | undefined) => rank.sort(local.all.value.filter(f), order.value, traits).map((m) => <Card key={m.id} m={m} />);
  const far = conn.value;
  return (
    <Page title="Models">
      <Device />
      <Sort value={order.value} all={HERE} onChange={(o) => { order.value = o; localStorage.setItem("order", o); }} />
      {order.value === "best" ? (
        <>
          <h2>Quick chat models</h2>{list((m) => m.job === "chat" && m.quick)}
          <h2>Slower chat models</h2>{list((m) => m.job === "chat" && !m.quick && !m.own)}
          <h2>From Hugging Face</h2>{list((m) => m.own)}
        </>
      ) : <><h2>Chat models</h2>{list((m) => m.job === "chat")}<h2>From Hugging Face</h2></>}
      <p>Search for more, or paste the link of a model.</p>
      <div class="ways"><button type="button" class="btn small" onClick={() => (hunting.value = true)}>Find a model</button></div>
      <h2>Pictures</h2>{list((m) => m.job === "picture")}
      <h2>{far?.link.pc ? "Your PC" : "Your PC or a borrowed graphics card"}</h2>
      <article class={`model-phone${who.value?.far ? " on" : ""}`}>
        {far ? (
          <>
            <header><b>{far.link.pc ? farName() : far.info.model}</b><span class={`rate ${up.value === "yes" ? "great" : "no"}`}>{up.value === "yes" ? "Connected" : up.value === "no" ? "Does not answer" : "Looking for it"}</span></header>
            <p>{far.link.pc ? far.info.gpu ? `With ${far.info.gpu}` : "Models on your PC" : `On ${far.info.gpu ?? "another computer"}`}</p>
            {far.info.models && far.info.models.length > 1 && <label class="field"><b>Who answers</b><select value={far.model ?? ""} onChange={(e) => { conn.value = { ...far, model: e.currentTarget.value || undefined }; save(conn.value); }}><option value="">Lumus picks: small for easy, big for hard</option>{far.info.models.map((m) => <option key={m.id} value={m.id}>{m.name}</option>)}</select></label>}
            <div class="ways">
              {who.value?.far ? <span class="used"><Icon name="check" />In use</span> : <button type="button" class="btn small" onClick={() => local.choose("chat", "far")}>Use</button>}
              <button type="button" class="btn small" onClick={() => (linking.value = "")}>{far.link.pc ? "Scan again" : "New link"}</button>
              {up.value === "no" && <button type="button" class="btn small" onClick={() => void look()}>Look again</button>}
              {up.value === "yes" && !far.link.pc && <button type="button" class="btn small" onClick={() => void halt(far.link).then(() => { forgetFar(); tell("The GPU is off."); }, () => tell("The GPU did not confirm that it stopped. Stop it in the notebook."))}>Stop GPU</button>}
              <button type="button" class="btn small quiet" onClick={forgetFar}>Disconnect</button>
            </div>
          </>
        ) : <><p>For bigger models than a phone can hold. What you write then goes to that computer.</p><div class="ways"><button type="button" class="btn small" onClick={() => (linking.value = "")}>Connect</button></div></>}
      </article>
      <DataSwitch />
      <p class="hint">Models come from Hugging Face. Lumus checks each file after the download. A chat model takes about half its size again once it is in use. Optimize times a model in every way this phone can run it and keeps the quickest. That takes a few minutes and does not change its answers.</p>
    </Page>
  );
}

function Pictures() {
  const [open, setOpen] = useState<Said | null>(null);
  const all = chats.value.flatMap((c) => c.messages.filter((m) => m.made)).sort((a, b) => (a.made! < b.made! ? 1 : -1));
  return (
    <Page title="Pictures">
      {!all.length && <div class="hello"><Mark size={84} /><p>What you draw shows up here.<br />Try "Draw a lighthouse at dusk" in a chat.</p></div>}
      <div class="wall">{all.map((m) => <button type="button" key={m.made} aria-label={m.text} onClick={() => setOpen(m)}><img src={`/made/${m.made}`} alt="" loading="lazy" /></button>)}</div>
      {open && (
        <div class="big-phone" role="dialog" aria-label={open.text} onClick={(e) => e.target === e.currentTarget && setOpen(null)}>
          <img src={`/made/${open.made}`} alt={open.text} />
          <p class="selectable">{open.text}</p>
          <div class="ways"><Saving name={open.made!} /><Button icon="x" label="Close picture" onClick={() => setOpen(null)} /></div>
        </div>
      )}
    </Page>
  );
}

/** Lumus as the assistant of the phone, behind the power button. */
function Assistant() {
  const [held, setHeld] = useState(() => local.phone!.assistant());
  useEffect(() => {
    const f = () => setHeld(local.phone!.assistant());
    document.addEventListener("visibilitychange", f);
    return () => document.removeEventListener("visibilitychange", f);
  }, []);
  const m = local.using("chat");
  return (
    <>
      <h2>Phone assistant</h2>
      <p>{held ? "Lumus is the assistant of this phone. Hold the power button or swipe up from a bottom corner, then speak." : "Lumus can take the place of the phone's assistant. It then opens when you hold the power button or swipe up from a bottom corner."}</p>
      <p>{m ? `${m.name} answers, on this phone.` : "It needs a chat model on this phone. Get one under Models."} Timers, alarms, the flashlight and opening apps work without a model, in English.</p>
      <div class="ways">
        <button type="button" class={`btn small${held ? "" : " primary"}`} onClick={() => local.phone!.assistantSettings()}>{held ? "Change assistant" : "Make Lumus the assistant"}</button>
        <button type="button" class="btn small" onClick={() => local.phone!.assistantTry()}>Try it</button>
      </div>
      <p class="hint">Android opens its settings. Tap Digital assistant app there and pick Lumus. If the power button shows the power menu instead, change it in Android under System, Gestures, Press and hold power button. A locked phone has to be unlocked first, and a wake word such as "Hey Google" does not open Lumus.</p>
    </>
  );
}

/** New versions of the app. */
function Updates() {
  const [now, setNow] = useState(() => JSON.parse(local.phone!.update()) as { version: string; auto: boolean; allowed: boolean });
  const [wait, setWait] = useState(false);
  const u = local.update.value;
  useEffect(() => setWait(false), [u]);
  const busy = u?.state === "loading" || u?.state === "installing";
  return (
    <>
      <h2>Updates</h2>
      <p>This is Lumus {now.version}.</p>
      <label class="tick-phone"><input type="checkbox" checked={now.auto} onChange={(e) => { const auto = e.currentTarget.checked; local.phone!.updateAuto(auto); setNow({ ...now, auto }); }} />Update by itself</label>
      <p class="hint">Looks for a new version on Wi-Fi and installs it while you are not using Lumus. Android asks you to confirm the first one.</p>
      <div class="ways">
        {u?.state === "found" || u?.state === "allow" || busy
          ? <button type="button" class="btn small primary" disabled={busy} onClick={() => local.phone!.updateLook(true)}>{busy ? "Updating" : "Update now"}</button>
          : <button type="button" class="btn small" disabled={wait} onClick={() => { setWait(true); local.phone!.updateLook(false); }}>{wait ? "Looking" : "Look for an update"}</button>}
      </div>
      {u && <p class={u.state === "failed" ? "err" : "hint"} role="status">{news(u)}</p>}
    </>
  );
}

const news = (u: NonNullable<typeof local.update.value>) =>
  u.state === "none" ? "You have the newest version."
    : u.state === "found" ? `Lumus ${u.text} is here.`
    : u.state === "allow" ? "Allow Lumus to install apps, come back and tap Update again."
    : u.state === "loading" ? `Loading Lumus ${u.text}, ${u.percent}%`
    : u.state === "installing" ? "Android installs the update. Lumus closes for that."
    : u.text;

/** What to do with the voice that is being looked for. Null when nobody is looking. */
const finding = signal<((id: string, name: string) => void) | null>(null);
const KINDS = ["Warm", "Soft", "Deep", "Calm", "Raspy", "Energetic", "British", "Dramatic", "Mysterious", "Character"];

/** Looks through the voices of Fish Audio and plays them. */
function Finder({ pick }: { pick: (id: string, name: string) => void }) {
  const [words, setWords] = useState("");
  const [asked, setAsked] = useState("");
  const [list, setList] = useState<local.Found[]>([]);
  const [page, setPage] = useState(1);
  const [more, setMore] = useState(false);
  const [wait, setWait] = useState(true);
  const [own, setOwn] = useState(false);
  const [err, setErr] = useState("");
  const ask = useRef("");
  const look = (w: string, n: number, mine = own) => {
    ask.current = newId();
    setErr(""); setWait(true); setAsked(w); setPage(n);
    if (n === 1) setList([]);
    local.phone!.fishFind(ask.current, w, navigator.language.slice(0, 2), n, mine);
  };
  useEffect(() => {
    const f = (e: local.Event) => {
      if (e.type !== "found" || e.ask !== ask.current) return;
      setWait(false);
      setMore(!!e.more);
      if (e.error) return setErr(e.error);
      setList((l) => [...l, ...(e.list ?? []).filter((v) => !l.some((x) => x.id === v.id))]);
    };
    local.others.add(f);
    look("", 1);
    return () => { local.others.delete(f); if (reading.value) local.phone!.hush(); };
  }, []);
  const play = (v: local.Found) => {
    if (reading.value === v.id) return local.phone!.hush();
    reading.value = v.id;
    local.phone!.sample(v.sample);
  };
  return (
    <div class="talk-phone over" role="dialog" aria-label="Find a voice">
      <header class="top"><Button icon="x" label="Close" onClick={() => (finding.value = null)} /><div><b>Find a voice</b></div><span class="round" /></header>
      <div class="page-phone">
        <form class="key-phone" onSubmit={(e) => { e.preventDefault(); look(words, 1); }}>
          <input type="text" aria-label="Search, or paste a link to a voice" placeholder="Search, or paste a voice link" autocapitalize="off" value={words} onInput={(e) => setWords(e.currentTarget.value)} />
          <button type="submit" class="btn">Search</button>
        </form>
        {!local.voicing.value.fish && <p class="err">You can listen to samples here. To have answers read with one of these voices, add a Fish Audio key under Settings first.</p>}
        {local.voicing.value.fish && <div class="ways">{[false, true].map((o) => <button type="button" class={`btn small${own === o ? " primary" : ""}`} key={String(o)} onClick={() => { setOwn(o); setWords(""); look("", 1, o); }}>{o ? "My own voices" : "By Fish Audio"}</button>)}</div>}
        {!own && <div class="ways">{KINDS.map((k) => <button type="button" class={`btn small${asked === k ? " primary" : ""}`} key={k} onClick={() => { const w = asked === k ? "" : k; setWords(w); look(w, 1); }}>{k}</button>)}</div>}
        {list.map((v) => (
          <article class="model-phone voice-found" key={v.id}>
            <div><b>{v.name}</b><small>{v.tags.join(", ")}</small></div>
            {v.sample && <Button icon={reading.value === v.id ? "stop" : "speech"} label={reading.value === v.id ? "Stop" : `Hear ${v.name}`} onClick={() => play(v)} />}
            <button type="button" class="btn small" onClick={() => batch(() => { pick(v.id, v.name); finding.value = null; })}>Use</button>
          </article>
        ))}
        {wait && <p class="hint" role="status">Looking for voices</p>}
        {err && <p class="err" role="alert">{err}</p>}
        {!wait && !err && !list.length && <p>{own && !asked ? "Your Fish Audio account has no voices of its own yet." : "No voice fits. Try another word."}</p>}
        {more && !wait && <button type="button" class="btn small" onClick={() => look(asked, page + 1)}>More voices</button>}
        <p class="hint">{!own && "These voices were made by Fish Audio. "}More are shared at <a href="https://fish.audio/discovery/">fish.audio</a>: copy the link of one and paste it above. Only use the voice of a real person with their permission.</p>
      </div>
    </div>
  );
}

/** Any voice there is, for Settings and for a profile. */
function VoicePick({ label, first, id, name, pick }: { label: string; first?: string; id: string; name?: string; pick: (id: string, name: string) => void }) {
  const now = local.voicing.value, list = now.key ? local.speakers.value ?? [] : [];
  const own = list.filter((v) => v.own), rest = list.filter((v) => !v.own);
  const phone = first ? "phone" : "";
  useEffect(() => { if (now.key && !local.speakers.value) local.phone!.voices(""); }, []);
  return (
    <>
      <label class="field">{label}
        <select value={id} onChange={(e) => { const v = e.currentTarget.value; pick(v, list.find((x) => x.id === v)?.name ?? (v === id ? name ?? "" : "")); }}>
          {first && <option value="">{first}</option>}
          <option value={phone}>The phone's own voice</option>
          {id && id !== phone && !list.some((v) => v.id === id) && <option value={id}>{name || "Chosen voice"}{id.startsWith("fish:") ? ", Fish Audio" : ", ElevenLabs"}</option>}
          {own.length > 0 && <optgroup label="Your ElevenLabs voices">{own.map((v) => <option key={v.id} value={v.id}>{v.name}</option>)}</optgroup>}
          {rest.length > 0 && <optgroup label="Made by ElevenLabs">{rest.map((v) => <option key={v.id} value={v.id}>{v.name}</option>)}</optgroup>}
        </select>
      </label>
      {id.startsWith("fish:") && !now.fish && <p class="err">This voice needs a Fish Audio key. Add it under Settings, or the phone's own voice reads.</p>}
    </>
  );
}

/** A box for the key of a voice service, or a way to remove it. */
function Key({ name, have, type, save, forget, children }: { name: string; have: boolean; type: "fish" | "voices"; save: (key: string) => void; forget: () => void; children: preact.ComponentChildren }) {
  const [key, setKey] = useState("");
  const [wait, setWait] = useState(false);
  const [err, setErr] = useState("");
  useEffect(() => {
    const f = (e: local.Event) => {
      if (e.type !== type) return;
      setWait(false);
      local.heard();
      if (e.error) setErr(e.error);
      else setKey("");
    };
    local.others.add(f);
    return () => void local.others.delete(f);
  }, []);
  return (
    <article class="model-phone">
      <header><b>{name}</b>{have && <span class="rate great">Connected</span>}</header>
      {children}
      {have ? (
        <div class="ways">
          {type === "voices" && <button type="button" class="btn small" disabled={wait} onClick={() => { setErr(""); setWait(true); save(""); }}>Look for new voices</button>}
          <button type="button" class="btn small quiet" onClick={() => { if (!confirm(`Remove the ${name} key from this phone?`)) return; forget(); setErr(""); local.heard(); }}>Remove key</button>
        </div>
      ) : (
        <form class="key-phone" onSubmit={(e) => { e.preventDefault(); setErr(""); setWait(true); save(key); }}>
          <input type="password" aria-label={`${name} API key`} placeholder="API key" autocomplete="off" autocapitalize="off" spellcheck={false} value={key} onInput={(e) => setKey(e.currentTarget.value)} />
          <button type="submit" class="btn" disabled={wait || !key.trim()}>{wait ? "Checking" : "Save"}</button>
        </form>
      )}
      {err && <p class="err" role="alert">{err}</p>}
    </article>
  );
}

/** The phone's own voice, or one from Fish Audio or ElevenLabs. */
function Voices() {
  const now = local.voicing.value;
  const use = (id: string, name: string) => { local.phone!.voiceUse(id, name); local.heard(); };
  const test = "Hello, this is how I sound when I read your answers.";
  return (
    <>
      <h2>Voice</h2>
      <VoicePick label="Voice for reading aloud and for the assistant" id={now.id} name={now.name} pick={use} />
      <div class="ways">
        <button type="button" class="btn small primary" onClick={() => (finding.value = use)}>Find a voice</button>
        <button type="button" class="btn small" onClick={() => read(test)}>{reading.value === test ? "Stop" : "Hear it"}</button>
      </div>
      {local.mute.value && <p class="err" role="alert">{local.mute.value}</p>}
      {now.fish && !now.id && <p class="hint">Your Fish Audio key is saved. Tap Find a voice and pick one.</p>}
      <Key name="Fish Audio" have={now.fish} type="fish" save={(k) => local.phone!.fishKey(k)} forget={() => local.phone!.fishForget()}>
        <p>Many voices to choose from, free within limits that Fish Audio sets. {now.fish ? "Lumus only uses the free model." : <>Make a free account and a key under <a href="https://fish.audio/app/api-keys/">API keys</a>.</>}</p>
        {!now.fish && <p class="hint">Lumus only uses the free model. Leave the API credit of the account at zero, and nothing can be charged should Fish Audio change that model.</p>}
      </Key>
      <Key name="ElevenLabs" have={now.key} type="voices" save={(k) => local.phone!.voices(k)} forget={() => { local.phone!.voiceForget(); local.speakers.value = null; }}>
        <p>Voices you made or cloned at ElevenLabs. Its keys need a paid plan or credits. {!now.key && <>Make one under <a href="https://elevenlabs.io/app/settings/api-keys">API keys</a> with access to Text to Speech and to reading Voices.</>}</p>
      </Key>
      <p class="hint">With a voice from Fish Audio or ElevenLabs, the text that is read aloud goes to that service, which may keep it. Keys are stored encrypted on this phone. When a service does not answer, the phone's own voice reads.</p>
    </>
  );
}

function Settings() {
  return (
    <Page title="Settings">
      <label class="field">What Lumus should know or do in every chat
        <textarea rows={5} placeholder="For example: Keep answers short. I cook without nuts." value={rules.value} onInput={(e) => { rules.value = e.currentTarget.value; localStorage.setItem("rules", rules.value); }} />
      </label>
      {local.able && (
        <>
          <DataSwitch />
          <label class="tick-phone"><input type="checkbox" checked={graphics.value} onChange={(e) => { graphics.value = e.currentTarget.checked; localStorage.setItem("graphics", graphics.value ? "1" : "0"); local.phone!.run(JSON.stringify({ do: "graphics" })); }} />Use the graphics chip where it works</label>
          <p class="hint">Faster on many phones. If the chip fails with a model, Lumus uses the processor for it from then on. Switch this off and on to try the chip again.</p>
          <Assistant />
          <Voices />
          <Updates />
        </>
      )}
      <h2>Privacy</h2>
      <p>Chats, pictures and instructions are kept on this phone. Models that run here send nothing anywhere. With a borrowed graphics card, that chat goes to that computer. The microphone and the phone's own voice are built into Android and may go online for some languages. What a voice from Fish Audio or ElevenLabs reads goes to that service. Models come from Hugging Face, which sees what you search for there. New versions of Lumus come from GitHub.</p>
      <h2>Only on a computer</h2>
      <p>Videos, connectors and changing project files need Lumus for Windows. No phone has the memory for the video models.</p>
      <h2>Made with</h2>
      <p class="hint">LiteRT-LM by Google (Apache 2.0), ONNX Runtime by Microsoft (MIT). Gemma is made by Google and Qwen by Alibaba (both Apache 2.0), SDXS under the CreativeML OpenRAIL++ licence. SD Turbo: this Stability AI model is licensed under the Stability AI Community License, Copyright © Stability AI Ltd. All Rights Reserved.</p>
    </Page>
  );
}

/** Who is being made or changed. */
const editing = signal<profiles.Profile | null>(null);

function Editor({ first }: { first: profiles.Profile }) {
  const [p, setP] = useState(first);
  const old = profiles.all().some((x) => x.id === p.id);
  const pick = (voice: string, voiceName: string) => setP((x) => ({ ...x, voice, voiceName }));
  const ok = p.name.trim() && p.text.trim();
  const sample = `Hello, I am ${p.name.trim() || "here"}. How are you today?`;
  return (
    <form class="profile-edit" onSubmit={(e) => { e.preventDefault(); if (!ok) return; profiles.put({ ...p, name: p.name.trim(), text: p.text.trim() }); editing.value = null; }}>
      <label class="field">Name
        <input type="text" maxLength={40} value={p.name} onInput={(e) => setP({ ...p, name: e.currentTarget.value })} />
      </label>
      <label class="field">Who they are and how they talk
        <textarea rows={8} maxLength={2000} placeholder="For example: You are a patient chef who explains one step at a time." value={p.text} onInput={(e) => setP({ ...p, text: e.currentTarget.value })} />
      </label>
      <VoicePick label="Voice" first="The one from Settings" id={p.voice} name={p.voiceName} pick={pick} />
      <div class="ways">
        <button type="button" class="btn small" onClick={() => (finding.value = pick)}>Find a voice</button>
        <button type="button" class="btn small" onClick={() => read(sample, p.voice)}>{reading.value === sample ? "Stop" : "Hear voice"}</button>
      </div>
      <div class="ways">
        <button type="submit" class="btn small primary" disabled={!ok}>Save</button>
        <button type="button" class="btn small quiet" onClick={() => (editing.value = null)}>Cancel</button>
        {old && <button type="button" class="btn small quiet" onClick={() => { if (!confirm(`Delete ${first.name}? Your chats stay.`)) return; profiles.drop(p.id); editing.value = null; }}>Delete</button>}
      </div>
    </form>
  );
}

function Profiles() {
  const e = editing.value;
  if (e) return <Page title={e.name || "New profile"}><Editor key={e.id} first={e} /></Page>;
  const now = profiles.active();
  return (
    <Page title="Profiles">
      <p>Pick who you talk to. New chats and the phone assistant use the same one, and older chats stay with whoever they began with.</p>
      {profiles.all().map((p) => (
        <article class={`model-phone${p.id === now.id ? " on" : ""}`} key={p.id}>
          <header><b>{p.name}</b></header>
          <p class="about">{p.text || "The usual helper, without a role."}</p>
          <div class="ways">
            {p.id === now.id ? <span class="used"><Icon name="check" />In use</span> : <button type="button" class="btn small" onClick={() => profiles.use(p.id)}>Use</button>}
            {p.id === now.id && <button type="button" class="btn small" onClick={() => batch(() => { current.value = null; view.value = "talk"; })}>New chat</button>}
            {p.id !== profiles.LUMUS.id && <button type="button" class="btn small quiet" onClick={() => (editing.value = p)}>Edit</button>}
          </div>
        </article>
      ))}
      <h2>Make a profile</h2>
      <p>Start from one of these and change what you like, or start with an empty one.</p>
      <div class="ways">
        {profiles.PRESETS.map((x) => <button type="button" class="btn small" key={x.label} onClick={() => (editing.value = profiles.blank(x))}>{x.label}</button>)}
        <button type="button" class="btn small primary" onClick={() => (editing.value = profiles.blank())}>Empty profile</button>
      </div>
      <p class="hint">Profiles stay on this phone. They play a role and are always an AI. Small models forget their role sooner than big ones.</p>
    </Page>
  );
}

function Drawer() {
  const w = who.value;
  const go = (v: View) => batch(() => { view.value = v; drawer.value = false; editing.value = null; });
  return (
    <div class="drawer-back" onClick={(e) => e.target === e.currentTarget && (drawer.value = false)}>
      <aside class="drawer" aria-label="Chats">
        <header><Mark size={30} /><b>Lumus</b><span class="grow" /><Button icon="x" label="Close" onClick={() => (drawer.value = false)} /></header>
        <button type="button" class="new-chat" onClick={() => batch(() => { current.value = null; go("talk"); })}><Icon name="plus" />New chat</button>
        <nav>
          {chats.value.map((x) => (
            <div class={`row${current.value?.id === x.id ? " on" : ""}`} key={x.id}>
              <button type="button" onClick={() => batch(() => { current.value = x; go("talk"); })}>{running.value[x.id] && <span class="lamp" />}<span>{x.title}</span></button>
              <Button icon="trash" label={`Delete ${x.title}`} onClick={() => confirm(`Delete "${x.title}"?`) && remove(x)} />
            </div>
          ))}
          {!chats.value.length && <p class="hint">Your chats show up here. They stay on this phone.</p>}
        </nav>
        <footer>
          {local.able ? (
            <>
              <button type="button" onClick={() => go("models")}><Icon name="models" /><span>Models<small>{w?.name ?? "None yet"}</small></span></button>
              <button type="button" onClick={() => go("pictures")}><Icon name="library" /><span>Pictures</span></button>
            </>
          ) : conn.value && (
            <>
              <p><span class={`lamp${up.value === "yes" ? "" : " off"}`} /> <b>{conn.value.link.pc ? farName() : conn.value.info.model}</b></p>
              <button type="button" onClick={() => batch(() => { linking.value = ""; drawer.value = false; })}><Icon name="connect" /><span>{conn.value.link.pc ? "Connect again" : "New link"}</span></button>
              <button type="button" onClick={() => { forgetFar(); drawer.value = false; }}><Icon name="x" /><span>Disconnect</span></button>
            </>
          )}
          {local.able && <button type="button" onClick={() => go("profiles")}><Icon name="chat" /><span>Profiles<small>{profiles.active().name}</small></span></button>}
          <button type="button" onClick={() => go("settings")}><Icon name="settings" /><span>Settings</span></button>
        </footer>
      </aside>
    </div>
  );
}

function Saving({ name }: { name: string }) {
  const put = (share: boolean) => tell(local.phone!.keep(name, share) ? "Saved to your gallery." : "This phone does not let Lumus save pictures. Take a screenshot instead.");
  return <><Button icon="down" label="Save to gallery" onClick={() => put(false)} /><Button icon="share" label="Share" onClick={() => put(true)} /></>;
}

function read(text: string, voice = "") {
  if (reading.value === text) return local.phone!.hush();
  reading.value = text;
  local.mute.value = "";
  local.phone!.speak(local.spoken(text), voice);
}

function Bubble({ m, busy, retry, voice }: { m: Said; busy: boolean; retry?: () => void; voice: string }) {
  const html = useMemo(() => (m.role === "assistant" && !m.made ? markdown(m.text) : ""), [m.text, m.made]);
  const page = useMemo(() => (busy || m.role === "user" || !local.able ? null : local.pageIn(m.text)), [busy, m.text]);
  if (m.role === "user") return <div class="you">{m.image && <img src={m.image} alt="Attached picture" />}{m.text && <p class="selectable">{m.text}</p>}</div>;
  if (m.made) return (
    <div class="it">
      <img class="made" src={`/made/${m.made}`} alt={m.text} />
      <div class="tools"><Saving name={m.made} />{retry && <Button icon="retry" label="Draw again" onClick={retry} />}</div>
    </div>
  );
  return (
    <div class="it">
      {m.thinking && <details><summary>{busy && !m.text ? "Thinking" : "Thoughts"}</summary><p class="selectable">{m.thinking}</p></details>}
      <div class="md selectable" dangerouslySetInnerHTML={{ __html: html }} />
      {page && <button type="button" class="btn small run" onClick={() => local.phone!.preview(page)}><Icon name="play" />Run this page</button>}
      {!busy && (
        <div class="tools">
          <Button icon="copy" label="Copy answer" onClick={() => copy(m.text)} />
          {local.able && m.text && <Button icon={reading.value === m.text ? "stop" : "speech"} label={reading.value === m.text ? "Stop reading" : "Read aloud"} onClick={() => read(m.text, voice)} />}
          {retry && <Button icon="retry" label="Try again" onClick={retry} />}
        </div>
      )}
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
  const w = who.value;
  // With only a picture model there is nothing else to do.
  const draw = !!painter.value && (drawing.value || !w);
  useEffect(() => { if (!w && painter.value) drawing.value = true; }, [w, painter.value]);
  useLayoutEffect(() => {
    const b = box.current!;
    b.style.height = "0";
    b.style.height = `${Math.min(b.scrollHeight, 160)}px`;
  }, [text]);
  useEffect(() => {
    const f = (e: local.Event) => { if (e.type === "heard") setText((t) => (t.trim() ? `${t.trimEnd()} ${e.text}` : e.text)); };
    local.others.add(f);
    return () => void local.others.delete(f);
  }, []);
  const go = () => {
    if (busy || (!text.trim() && !image)) return;
    if (!send(text, image)) return;
    setText("");
    setImage(undefined);
  };
  return (
    <div class="write">
      {image && <div class="picked"><img src={image} alt="Picture to send" /><Button icon="x" label="Remove picture" onClick={() => setImage(undefined)} /></div>}
      <textarea ref={box} rows={1} placeholder={draw ? "Describe a picture" : "Message"} aria-label="Message" value={text} onInput={(e) => setText(e.currentTarget.value)}
        onFocus={() => { if (w?.here && !draw && !Object.keys(running.value).length) local.warm(w.here, current.value?.messages ?? [], current.value ? profiles.of(current.value.as) : profiles.active(), rules.value, think.value); }} />
      <div class="write-row">
        {w?.sees && !draw && <Button icon="images" label="Add a picture" onClick={() => file.current?.click()} />}
        <input ref={file} type="file" accept="image/*" hidden onChange={(e) => { const f = e.currentTarget.files?.[0]; e.currentTarget.value = ""; if (f) shrink(f).then(setImage, () => tell("This picture could not be opened.")); }} />
        {painter.value && <button type="button" class={`chip${draw ? " on" : ""}`} aria-pressed={draw} onClick={() => { drawing.value = !w || !drawing.value; if (drawing.value) setImage(undefined); }}>Draw</button>}
        {w?.thinks && !draw && <button type="button" class={`chip${think.value ? " on" : ""}`} aria-pressed={think.value} onClick={() => { think.value = !think.value; localStorage.setItem("think", think.value ? "1" : "0"); }}>Think longer</button>}
        <span class="grow" />
        {local.able && !busy && <Button icon="mic" label="Speak" onClick={() => local.phone!.listen()} />}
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
  const w = who.value;
  const lost = !!w?.far && up.value === "no";
  const as = c ? profiles.of(c.as) : profiles.active();
  const role = as.id !== profiles.LUMUS.id;
  return (
    <div class="talk-phone">
      <header class="top">
        <Button icon="menu" label="Menu" onClick={() => (drawer.value = true)} />
        <div><b>{c?.title ?? "New chat"}</b><small>{role && `${as.name}, `}{lost ? "Not connected" : w ? `${w.name}${w.here ? ", on this phone" : w.far?.link.pc ? `, on ${farName()}` : ""}` : painter.value?.name}</small></div>
        <Button icon="plus" label="New chat" onClick={() => (current.value = null)} />
      </header>
      {lost && w?.far?.link.pc && <button type="button" class="lost" onClick={() => void look()}>{farName()} does not answer. It has to be on, with Lumus open. Tap to look again{local.mine.value.some((m) => m.job === "chat") ? ", or pick a model on this phone under Models" : ""}.</button>}
      {lost && !w?.far?.link.pc && <button type="button" class="lost" onClick={() => (linking.value = "")}>The GPU does not answer. Tap to connect with a new link{local.mine.value.some((m) => m.job === "chat") ? ", or pick a model on this phone under Models" : ""}.</button>}
      {local.update.value && local.update.value.state !== "none" && <button type="button" class="fresh" onClick={() => local.phone!.updateLook(true)}>{news(local.update.value)}{local.update.value.state === "found" && " Tap to update."}</button>}
      <div class="list-phone" ref={list} onScroll={(e) => { const l = e.currentTarget; stick.current = l.scrollHeight - l.scrollTop - l.clientHeight < 60; }}
        onClick={(e) => { const b = (e.target as HTMLElement).closest("[data-copy]"); if (b) copy(b.closest(".code")?.querySelector("code")?.textContent ?? ""); }}>
        {!c && <div class="hello"><Mark size={96} /><h1>{role ? `Talk to ${as.name}` : "What do you need?"}</h1></div>}
        {c?.messages.map((m, i) => <Bubble key={i} m={m} voice={as.voice} busy={busy && i === c.messages.length - 1} retry={i === c.messages.length - 1 && m.role === "assistant" ? () => again(c) : undefined} />)}
        {busy && last?.role === "user" && <p class="waiting" role="status"><Mark size={26} lit /> {steps.value[c.id] ?? "Waiting for the first words"}</p>}
        {c && !busy && last?.role === "user" && <button type="button" class="btn" onClick={() => again(c)}><Icon name="retry" />Try again</button>}
      </div>
      <Composer busy={busy} />
    </div>
  );
}

function App() {
  useEffect(() => {
    void load().then((l) => {
      // A talk with the assistant may have come in before the stored chats.
      chats.value = [...chats.value.filter((c) => !l.some((x) => x.id === c.id)), ...l];
      // Answers go on while the app is closed.
      for (const c of l) if (c.job) void collect({ ...c, messages: c.messages.at(-1)?.role === "assistant" ? c.messages.slice(0, -1) : c.messages }, false);
    }, () => tell("Your chats could not be opened."));
    local.look();
    if (local.able && (JSON.parse(local.phone!.update()) as { auto: boolean }).auto) queueMicrotask(() => local.phone!.updateLook(false));
    const hear = (e: local.Event) => {
      if (e.type === "near") hearNear(e);
      if (e.type === "trouble") { tell(e.text); local.mute.value = e.text; }
      if (e.type === "update") local.update.value = e;
      if (e.type === "quiet") reading.value = null;
      if (e.type === "voices" && e.list) local.speakers.value = e.list;
    };
    local.others.add(hear);
    void look();
    const back = () => {
      if (document.visibilityState !== "visible") return;
      local.look();
      if (!Object.keys(running.value).length) void look();
    };
    document.addEventListener("visibilitychange", back);
    return () => { local.others.delete(hear); document.removeEventListener("visibilitychange", back); };
  }, []);
  const ready = who.value || painter.value;
  const v = view.value;
  // Once the first downloads are in, the chat opens by itself.
  if (started.value && who.value) queueMicrotask(() => { if (started.value) { started.value = false; tell(`${who.value!.name} is ready.`); } });
  return (
    <>
      {linking.value !== null ? <Connect key={linking.value} given={linking.value} onDone={ready || local.able ? () => (linking.value = null) : undefined} />
        : v === "models" && local.able ? <Models />
        : v === "pictures" ? <Pictures />
        : v === "settings" ? <Settings />
        : v === "profiles" && local.able ? <Profiles />
        : ready ? <Talk />
        : local.able ? <Welcome /> : <Connect given="" />}
      {hunting.value && <Hunt />}
      {finding.value && <Finder pick={finding.value} />}
      {drawer.value && <Drawer />}
      {note.value && <div class="note" role="status">{note.value}</div>}
    </>
  );
}

window.lumusLink = (l) => (linking.value = l);
/** Goes on here with what was said to the assistant. */
window.lumusTalk = (turns, as) => {
  if (!turns.length) return;
  const c: Chat = { id: newId(), title: turns[0].text.slice(0, 48), updated: Date.now(), as, messages: turns.map((t) => ({ role: t.user ? "user" : "assistant", text: t.text })) };
  batch(() => { current.value = c; view.value = "talk"; drawer.value = false; linking.value = null; });
  put(c);
};
if (local.able) effect(() => { void graphics.value; local.assist(local.using("chat"), profiles.active(), rules.value); });
window.lumusBack = () => {
  if (finding.value) finding.value = null;
  else if (hunting.value) hunting.value = false;
  else if (drawer.value) drawer.value = false;
  else if (linking.value !== null && (conn.value || local.able)) linking.value = null;
  else if (view.value === "profiles" && editing.value) editing.value = null;
  else if (view.value !== "talk") view.value = "talk";
  else if (current.value) current.value = null;
  else return false;
  return true;
};
render(<App />, document.getElementById("app")!);
