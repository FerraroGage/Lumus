import { useEffect, useState } from "preact/hooks";
import { signal } from "@preact/signals";
import { open } from "@tauri-apps/plugin-dialog";
import { act, byId, call, downloadOf, downloads, models, overview, refresh, saveSettings, toast, tuning } from "./state";
import { count, gb, left, size } from "./format";
import { Working } from "./doing";
import { Icon } from "./icons";
import { OwnModels } from "./own";
import { goTo } from "./sections";
import * as rank from "./rank";
import { Button, Choice, confirm, Dialog, IconButton, Meter, Switch } from "./ui";
import type { Download, Find, HubFile, HubRepo, Model, Pace, Picks, Role } from "./types";

export const ROLE: Record<Role, string> = { chat: "Chat", code: "Coding", image: "Pictures", video: "Video", speech: "Voice", listen: "Dictation", embed: "Search" };
export const FIT = { great: "Runs well", slow: "Runs slowly", no: "Too big for this PC" };
const JOB: Record<Role, keyof Picks> = { chat: "conductor", code: "coder", image: "image", video: "video", speech: "speech", listen: "listen", embed: "embed" };
const isText = (r: Role) => r === "chat" || r === "code";
const tab = signal<"all" | "mine" | "more" | Role>("all");
const uncensoredOnly = signal(false);
const order = signal<rank.Order>(((o) => (o && o in rank.ORDERS ? o as rank.Order : "best"))(localStorage.getItem("lumus.order")));
const KINDS: Role[] = ["chat", "code", "image", "video", "speech", "listen", "embed"];
const traits = (m: Model): rank.Traits => {
  // Chat and coding models are the same kind. There is nothing to compare voices and the like with.
  const kind = Math.max(1, Math.min(...m.roles.map((r) => KINDS.indexOf(r))));
  return {
    kind, size: m.size, params: kind > 3 ? null : rank.billions(m.params) ?? rank.billions(m.name),
    steps: m.image?.steps, moe: m.moe, looped: m.looped, uncensored: m.uncensored, fit: m.fit, memory: m.needMb,
  };
};
/** What the list is sorted by, where it is not on the row anyway. */
function sortedBy(m: Model): string | null {
  if (order.value === "best" || order.value === "size") return null;
  if (order.value === "memory") return `Needs ${gb(m.needMb)} of memory`;
  const q = rank.quality(traits(m));
  return q === null ? null : `Quality about ${q}`;
}

export function Progress({ d }: { d: Download }) {
  const go = (action: string) => void act("download_action", { id: d.id, action });
  const text = {
    queued: "Waiting for its turn",
    downloading: [`${size(d.done)} of ${size(d.total)}`, d.speed ? `${size(d.speed)}/s` : "", left(d.done, d.total, d.speed)].filter(Boolean).join(", "),
    checking: "Checking the file",
    paused: `Paused at ${size(d.done)} of ${size(d.total)}`,
    failed: d.error ?? "Failed",
    done: "Ready",
  }[d.status];
  return (
    <div class={`dl ${d.status}`}>
      <Meter value={d.total ? d.done / d.total : 0} label={d.name} />
      <span class="dl-text">{text}</span>
      {(d.status === "downloading" || d.status === "queued") && <IconButton icon="pause" label="Pause" onClick={() => go("pause")} />}
      {(d.status === "paused" || d.status === "failed") && <Button small onClick={() => go("resume")}>{d.status === "failed" ? "Try again" : "Resume"}</Button>}
      {d.status !== "done" && d.status !== "checking" && <IconButton icon="x" label="Cancel" onClick={() => go("cancel")} />}
    </div>
  );
}

function Crew() {
  const o = overview.value!;
  const rows: { role: Role; label: string; text: string }[] = [
    { role: "chat", label: "Chat", text: "Answers you and sends each job to the right model" },
    { role: "code", label: "Coding", text: "Builds games and apps, edits files" },
    { role: "image", label: "Pictures", text: "Draws what you describe" },
    { role: "video", label: "Video", text: "Clips of a few seconds" },
    { role: "speech", label: "Voice", text: "Reads text out loud" },
  ];
  return (
    <section class="crew" aria-label="Models in use">
      {rows.map((r) => {
        const far = isText(r.role) && o.remote?.up;
        const list = models.value.filter((m) => m.installed && (m.id === "remote") === !!far && (m.roles.includes(r.role) || (isText(r.role) && m.roles.some(isText))));
        const use = o.inUse[JOB[r.role]];
        return (
          <label key={r.role}>
            <b>{r.label}</b>
            <span>{far ? "Runs on the remote GPU. Disconnect it in Connectors to choose here" : r.text}</span>
            <select disabled={!list.length || !!far} value={use ?? ""} onChange={(e) => void saveSettings({ [JOB[r.role]]: e.currentTarget.value })}>
              {!list.length && <option value="">None installed</option>}
              {list.map((m) => <option value={m.id}>{m.name}</option>)}
            </select>
          </label>
        );
      })}
    </section>
  );
}

const pace = (p: Pace) => `${Math.round(p.write * 0.75)} words a second`;
const isCloud = (m: Model) => m.id === "remote" || m.id === "cloud" || m.id.startsWith("cloud:");

/** Tries out the ways to run a model and keeps the quickest. */
async function faster(m: Model) {
  try {
    const t = await call<{ before: Pace; after: Pace }>("tune", { id: m.id });
    toast(t.after.write > t.before.write * 1.03 ? `${m.name} now writes ${pace(t.after)}. It was ${Math.round(t.before.write * 0.75)}.` : `${m.name} already ran as quickly as it can here.`);
  } catch (e) {
    toast(String(e), !String(e).startsWith("Stopped"));
  }
  await refresh();
}
function Tuning({ m }: { m: Model }) {
  const t = tuning.value;
  if (t?.model !== m.id) return null;
  return (
    <div class="dl tuning">
      <Meter value={t.of ? t.done / t.of : 0} label={`Making ${m.name} faster`} />
      <span class="dl-text">{t.text}{t.first && t.best && t.best.write > t.first.write * 1.02 ? `, ${Math.round(t.first.write * 0.75)} to ${pace(t.best)}` : t.first ? `, ${pace(t.first)}` : ""}</span>
      <Button small kind="quiet" onClick={() => void act("stop_tuning")}>Stop</Button>
    </div>
  );
}

/** Which model answers what, in a sentence. */
function Pair() {
  const o = overview.value!;
  const s = o.settings;
  return (
    <div class="pair">
      <Icon name="bolt" />
      <p>{!s.sizes.on ? "One model answers everything." : o.pair ? <><b>{o.pair.quick}</b> answers what is easy, <b>{o.pair.strong}</b> what is hard.</> : "Get a second chat model of another size, and the small one answers what is easy."}</p>
      <Button small kind="quiet" onClick={() => goTo("speed")}>Change</Button>
    </div>
  );
}

function Row({ m }: { m: Model }) {
  const d = downloadOf(m.id);
  const working = d && d.status !== "done";
  const remove = () =>
    confirm(`Remove ${m.name}?`, m.externalPath ? "It leaves the list. Your file stays where it is." : `This frees up to ${size(m.size)}. You can download it again later.`, "Remove", async () => { await act("delete_model", { id: m.id }); await refresh(); });
  return (
    <li class={`model${m.installed ? " have" : ""}`}>
      <div class="model-main">
        <h3>{m.name}{m.uncensored && <em>Uncensored</em>}</h3>
        <p>{m.summary}</p>
        {m.waits && <p class="warn">The engine cannot run this kind of model yet. Once it can, an engine update unlocks it here.</p>}
        <p class="facts"><span>{m.maker}</span>{m.params && <span>{m.params}</span>}<span>{m.roles.map((r) => ROLE[r]).join(", ")}</span>{m.files.some((f) => f.kind === "vision") && <span>Sees pictures</span>}{m.installed && m.ahead && <span>Guesses words ahead</span>}<span>{m.license}</span></p>
      </div>
      <div class={`fit ${m.fit}`}><span class="lamp" />{FIT[m.fit]}<small>{size(m.size)}</small>{m.tuned && <small title={`Before: ${pace(m.tuned.before)}`}>{pace(m.tuned.after)}</small>}{sortedBy(m) && <small>{sortedBy(m)}</small>}</div>
      <div class="model-act">
        {m.installed ? <>{m.roles.some(isText) && !m.waits ? <Button small icon="bolt" disabled={!!tuning.value} title={m.tuned ? "Measure again, for example after an engine update" : "Tries a few ways to run it on this PC and keeps the quickest. Takes some minutes."} onClick={() => void faster(m)}>{m.tuned ? "Measure again" : "Make faster"}</Button> : <span class="have-it"><Icon name="check" size={15} />Installed</span>}<IconButton icon="trash" label={`Remove ${m.name}`} onClick={remove} /></>
          : m.waits ? !downloadOf("engine-text") && <Button small onClick={() => void act("download_engine", { engine: "text" })}>Update engine</Button>
          : !working && <Button small icon="down" kind={m.fit === "great" ? "primary" : "plain"} disabled={m.fit === "no"} title={m.fit === "no" ? `Needs about ${gb(m.needMb)} of memory` : undefined} onClick={() => void act("download", { ids: [m.id] })}>Get</Button>}
      </div>
      {working && <Progress d={d} />}
      <Tuning m={m} />
    </li>
  );
}

function HubDialog({ onClose }: { onClose: () => void }) {
  const [q, setQ] = useState("");
  const [repos, setRepos] = useState<HubRepo[] | null>(null);
  const [repo, setRepo] = useState<HubRepo | null>(null);
  const [files, setFiles] = useState<HubFile[] | null>(null);
  const [role, setRole] = useState<Role>("chat");
  const [err, setErr] = useState("");
  const o = overview.value!;
  const cards = o.hardware.gpus.filter((g) => g.vramMb >= 2048);
  const room = (o.settings.cards !== "one" ? cards : cards.slice(0, 1)).reduce((n, g) => n + g.vramMb, 0);
  useEffect(() => {
    setErr("");
    let on = true;
    const t = setTimeout(() => call<HubRepo[]>("hub_search", { query: q }).then((r) => on && setRepos(r), (e) => on && setErr(String(e))), q ? 350 : 0);
    return () => { on = false; clearTimeout(t); };
  }, [q]);
  useEffect(() => {
    if (!repo) return;
    setFiles(null);
    setErr("");
    setRole(/cod(er|ing|e)/i.test(repo.id) ? "code" : "chat");
    call<HubFile[]>("hub_files", { repo: repo.id }).then(setFiles, (e) => setErr(String(e)));
  }, [repo]);
  const vision = files?.find((f) => f.kind === "vision") ?? null;
  const get = async (f: HubFile) => {
    if ((await act("add_from_hub", { pick: { repo: repo!.id, path: f.path, size: f.size, more: f.more, vision: vision && { path: vision.path, size: vision.size }, role } })) === undefined) return;
    await refresh();
    onClose();
  };
  return (
    <Dialog title={repo ? repo.id : "Find on Hugging Face"} wide onClose={onClose}>
      {err && <p class="err">{err}</p>}
      {!repo ? (
        <>
          <label class="find big"><Icon name="search" size={17} /><input autofocus placeholder="Search GGUF models by name" value={q} onInput={(e) => setQ(e.currentTarget.value)} /></label>
          <ul class="hub">
            {repos?.map((r) => <li><button type="button" onClick={() => setRepo(r)}><span>{r.id}</span>{r.gated && <em>Needs an account</em>}<small>{count(r.downloads)} downloads</small></button></li>)}
            {repos?.length === 0 && <p class="none">Nothing found. Try a shorter name.</p>}
            {!repos && !err && <p class="none busy"><Working doing="browse" />Searching</p>}
          </ul>
        </>
      ) : (
        <>
          <div class="hub-bar"><Button small kind="quiet" onClick={() => { setRepo(null); setErr(""); }}>Back to results</Button><Choice label="Use for" value={role === "image" ? "chat" : role} onChange={(v) => setRole(v)} options={[{ value: "chat", label: "Use for chat" }, { value: "code", label: "Use for coding" }]} /></div>
          <p class="hint">Bigger files give better answers and need more memory. Q4_K_M is a good middle.</p>
          <ul class="hub">
            {files?.filter((f) => f.kind === "model").map((f) => {
              const all = f.size + f.more.reduce((n, p) => n + p.size, 0);
              const mb = all / 1048576;
              return <li><button type="button" onClick={() => void get(f)}><span>{f.path.replace(/-00001-of-\d+/, "")}</span>{room > 0 && mb + 1500 < room && <em class="ok">Fits your graphics card</em>}<small>{size(all)}</small></button></li>;
            })}
            {files && !files.some((f) => f.kind === "model") && <p class="none">There is no GGUF model here.</p>}
            {!files && !err && <p class="none busy"><Working doing="browse" />Loading files</p>}
          </ul>
        </>
      )}
    </Dialog>
  );
}

const DAY = 86400000;
const looked = (t: number) => { const d = Math.floor((Date.now() - t) / DAY); return d < 1 ? "today" : d === 1 ? "yesterday" : `${d} days ago`; };

/** Points out a better video model than the one in use, when this PC can run it well. */
function BetterVideo() {
  const o = overview.value!;
  const m = byId(o.starter.video);
  const key = `lumus.later.${m?.id}`;
  const [later, setLater] = useState(() => !!localStorage.getItem(key));
  const d = m && downloadOf(m.id);
  const working = d && d.status !== "done";
  const has = byId(o.inUse.video);
  if (!m || m.installed || (!working && (later || m.fit !== "great")) || (has && models.value.indexOf(has) < models.value.indexOf(m))) return null;
  const tight = o.freeSpace !== null && m.size + 2e9 > o.freeSpace;
  return (
    <section class="better" aria-label="Better video model">
      {working ? <Working doing="film" size={34} /> : <Icon name="video" size={30} />}
      <div>
        <h2>{has ? "A better video model fits this PC" : "This PC can make videos"}</h2>
        <p>{m.name} {m.files.some((f) => f.kind === "sound") ? "is larger and makes videos with sound" : "is larger"}. {tight ? `The download is ${size(m.size)}, and only ${size(o.freeSpace!)} is free on the disk.` : `The download is ${size(m.size)}. Lumus uses it for videos once it is ready.`}</p>
      </div>
      {working ? <Progress d={d} /> : <div class="better-act">
        <Button kind="primary" icon="down" disabled={tight} onClick={async () => { if ((await act("download", { ids: [m.id] })) !== undefined) await saveSettings({ video: m.id }); }}>Download</Button>
        <Button kind="quiet" onClick={() => { localStorage.setItem(key, "1"); setLater(true); }}>Not now</Button>
      </div>}
    </section>
  );
}

/** New models from Hugging Face that run on this PC, picked by the chat model. */
function Finds() {
  const o = overview.value!;
  const [err, setErr] = useState("");
  const { checked, list } = o.finds;
  const look = async (asked: boolean) => {
    setErr("");
    try { await call("find_models"); } catch (e) { if (asked) setErr(String(e)); }
    await refresh();
  };
  useEffect(() => {
    if (o.settings.findModels && !o.finding && Date.now() - checked > 3 * DAY) void look(false);
  }, []);
  const get = async (f: Find) => {
    const { path, size, more } = f.file;
    await act("add_from_hub", { pick: { repo: f.repo, path, size, more, vision: f.vision, role: f.role } });
    await refresh();
  };
  return (
    <section class="finds" aria-label="New models">
      <header>
        <h2>New models</h2>
        <p class={o.finding ? "busy" : ""}>{o.finding && <Working doing="browse" />}{o.finding ? "Looking on Hugging Face and choosing. This can take a minute." : checked ? `Looked ${looked(checked)}` : "Finds new models that run on this PC."}</p>
        <span class="grow" />
        <Button small icon="search" disabled={o.finding} onClick={() => void look(true)}>{o.finding ? "Looking" : "Look now"}</Button>
      </header>
      {err && <p class="err" role="alert">{err}</p>}
      {list.length > 0 && <p class="hint">{list[0].why ? "Picked by your chat model from what is popular now." : "What is popular now."} Nobody has tested these with Lumus, and the remarks come from what their makers say.</p>}
      <ul class="models">
        {list.map((f) => {
          const added = models.value.find((m) => m.files.some((x) => x.repo === f.repo));
          const d = added && downloadOf(added.id);
          const working = d && d.status !== "done";
          return <li class="model" key={f.repo}>
            <div class="model-main">
              <h3>{f.name}{f.uncensored && <em>Uncensored</em>}</h3>
              {f.why && <p>{f.why}</p>}
              <p class="facts"><span>{f.maker}</span><span>{ROLE[f.role]}</span><span>From {f.created}</span><span>{count(f.downloads)} downloads</span><span><button type="button" class="link" onClick={() => void act("open_link", { url: `https://huggingface.co/${f.repo}` })}>Model page</button></span></p>
            </div>
            <div class={`fit ${f.fit}`}><span class="lamp" />{FIT[f.fit]}<small>{size(f.size + (f.vision?.size ?? 0))}</small></div>
            <div class="model-act">{!working && <Button small icon="down" onClick={() => void get(f)}>Get</Button>}</div>
            {working && <Progress d={d} />}
          </li>;
        })}
      </ul>
      {!!checked && !list.length && !o.finding && <p class="none">Nothing new that fits this PC.</p>}
    </section>
  );
}

/** Models that go over some of their layers several times. */
function Looped() {
  const list = models.value.filter((m) => m.looped && !m.installed);
  if (!list.length) return null;
  return (
    <section class="finds" aria-label="Looped models">
      <header><h2>Looped models</h2><p>They run some of their layers several times for each word. That gives better answers for their size and takes longer.</p></header>
      <ul class="models">{list.map((m) => <Row key={m.id} m={m} />)}</ul>
    </section>
  );
}

export function ModelsPage() {
  const o = overview.value!;
  const [hub, setHub] = useState(false);
  const [q, setQ] = useState("");
  const words = q.trim().toLowerCase().split(/\s+/);
  const [file, setFile] = useState<string | null>(null);
  const t = tab.value;
  const cards = o.hardware.gpus.filter((g) => g.vramMb >= 2048);
  const fits = { great: 0, slow: 1, no: 2 };
  const list = rank.sort(models.value
    .filter((m) => !isCloud(m))
    .filter((m) => (t === "all" ? !m.looped || m.installed : t === "mine" ? m.installed || !!downloadOf(m.id) : t === "more" ? m.roles.some((r) => r === "listen" || r === "embed") : m.roles.includes(t)) && (!uncensoredOnly.value || m.uncensored) && words.every((w) => `${m.name} ${m.maker} ${m.summary}`.toLowerCase().includes(w)))
    .map((m, i) => ({ m, i }))
    .sort((a, b) => fits[a.m.fit] - fits[b.m.fit] || a.i - b.i)
    .map((x) => x.m), order.value, traits, cards.length ? rank.CARD : undefined);
  const engines = downloads.value.filter((d) => d.id.startsWith("engine-") && d.status !== "done");
  const pick = async () => {
    const p = (await open({ title: "Choose a model file", filters: [{ name: "Model files", extensions: ["gguf", "safetensors", "ckpt"] }] })) as string | null;
    if (!p) return;
    if (/\.gguf$/i.test(p)) setFile(p);
    else if (await act("add_file", { path: p, role: "image" })) await refresh();
  };
  return (
    <div class="page">
      <header class="page-head">
        <h1>Models</h1>
        <p>{cards.length ? cards.map((g) => `${g.name}, ${gb(g.vramMb)}`).join(" and ") : "No separate graphics card"}, {gb(o.hardware.ramMb)} memory{o.freeSpace !== null && `, ${size(o.freeSpace)} free on disk`}</p>
        <span class="grow" />
        <Button icon="file" onClick={() => void pick()}>Add a file</Button>
        <Button icon="search" onClick={() => setHub(true)}>Find on Hugging Face</Button>
      </header>
      <Crew />
      {o.models.some((m) => m.installed && m.roles.includes("chat")) && <Pair />}
      <OwnModels />
      <BetterVideo />
      <Finds />
      <Looped />
      {engines.map((d) => <div class="engine-dl"><b>{d.name}</b><Progress d={d} /></div>)}
      <div class="filters">
        <Choice label="Show" value={t} onChange={(v) => (tab.value = v)} options={[{ value: "all", label: "All" }, { value: "chat", label: "Chat" }, { value: "code", label: "Coding" }, { value: "image", label: "Pictures" }, { value: "video", label: "Video" }, { value: "speech", label: "Voice" }, { value: "more", label: "Other" }, { value: "mine", label: "On this PC" }]} />
        <label class="find"><Icon name="search" size={15} /><input placeholder="Find a model" value={q} onInput={(e) => setQ(e.currentTarget.value)} /></label>
        <label class="toggle"><Switch label="Uncensored only" on={uncensoredOnly.value} onChange={(v) => (uncensoredOnly.value = v)} />Uncensored only</label>
        <label class="sort">Sort by<select value={order.value} onChange={(e) => { order.value = e.currentTarget.value as rank.Order; localStorage.setItem("lumus.order", order.value); }}>{(["best", "speed", "quality", "both", "dense", "light", "size", "memory"] as rank.Order[]).map((k) => <option key={k} value={k}>{rank.ORDERS[k].name}</option>)}</select></label>
      </div>
      {uncensoredOnly.value && <p class="hint">These answer things most models refuse. They can also be wrong or offensive with full confidence, so use your own judgment.</p>}
      {order.value !== "best" && <p class="hint">{rank.ORDERS[order.value].about}{order.value !== "size" && order.value !== "memory" && " Quality, up to 99, and speed are estimates from the size and kind of each model, not tests."}</p>}
      <ul class="models">{list.map((m) => <Row key={m.id} m={m} />)}</ul>
      {list.length === 0 && <p class="none">{t === "mine" ? "Nothing downloaded yet." : "No model matches."}</p>}
      {hub && <HubDialog onClose={() => setHub(false)} />}
      {file && (
        <Dialog title="What is this model for?" onClose={() => setFile(null)}>
          <p class="selectable">{file}</p>
          <footer>
            {(["chat", "code", "image"] as Role[]).map((r) => <Button onClick={async () => { const ok = await act("add_file", { path: file, role: r }); setFile(null); if (ok) await refresh(); }}>{ROLE[r]}</Button>)}
          </footer>
        </Dialog>
      )}
    </div>
  );
}

export const nameOf = (id: string | null) => byId(id)?.name;
