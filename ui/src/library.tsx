import { useEffect, useRef, useState } from "preact/hooks";
import { signal } from "@preact/signals";
import { save } from "@tauri-apps/plugin-dialog";
import { act, byId, drawing, installed, loadPictures, overview, page, pictures, settings, src, toast } from "./state";
import { playThrough } from "./sound";
import { Icon } from "./icons";
import { Button, Choice, confirm, copy, Dialog, Meter } from "./ui";
import type { ImageInfo } from "./types";

type Shape = "square" | "wide" | "tall";
const form = signal({ prompt: "", negative: "", shape: "square" as Shape, steps: 0, seed: "", model: "" });
const set = (p: Partial<typeof form.value>) => (form.value = { ...form.value, ...p });

const SOUNDS = ["coin", "jump", "laser", "explosion", "hit", "powerup", "click", "step", "splash", "alarm", "win", "lose"];

const waiting = signal<string | null>(null);
let stopped = false;
/** Makes things one after another and shows how far along it is on the Library page. */
async function make(label: string, requests: object[]) {
  if (waiting.value) return toast("Something is already being made. Wait for it or stop it first.", true);
  stopped = false;
  for (const [i, request] of requests.entries()) {
    waiting.value = requests.length > 1 ? `${label}, ${i + 1} of ${requests.length}` : label;
    drawing.value = null;
    if (stopped || !(await act<ImageInfo>("draw", { request }))) break;
  }
  waiting.value = null;
  drawing.value = null;
  await loadPictures();
}

const WORD = { image: "picture", video: "video", audio: "recording" };
const EXT = { image: "png", video: "webm", audio: "wav" };

async function keep(m: ImageInfo) {
  const ext = EXT[m.kind];
  const to = await save({ defaultPath: `${m.prompt.slice(0, 40).replace(/[^\w ]+/g, "").trim() || WORD[m.kind]}.${ext}`, filters: [{ name: ext.toUpperCase(), extensions: [ext] }] });
  if (to && (await act("save_image", { path: m.path, to })) !== undefined) toast("Saved.");
}

/** Players ask for pieces of a file, which not every web view can do for local files, so the whole clip is read first. */
function useClip(path: string) {
  const [url, setUrl] = useState<string | undefined>();
  const [bad, setBad] = useState(false);
  useEffect(() => {
    let made = "";
    let on = true;
    fetch(src(path)).then((r) => (r.ok ? r.blob() : Promise.reject(r.status))).then((b) => { if (on) setUrl((made = URL.createObjectURL(b))); }, () => on && setBad(true));
    return () => { on = false; if (made) URL.revokeObjectURL(made); };
  }, [path]);
  return { url, bad };
}
const Gone = () => <p class="none">This file is no longer there.</p>;
export function Film({ m, controls = true, loud = false }: { m: ImageInfo; controls?: boolean; loud?: boolean }) {
  const { url, bad } = useClip(m.path);
  const v = useRef<HTMLVideoElement>(null);
  useEffect(() => { if (loud || controls) void playThrough(v.current, settings.value?.sound.speaker ?? null); }, [url]);
  return bad ? <Gone /> : <video ref={v} class="film" src={url} controls={controls} loop muted={!loud} playsInline autoPlay={controls} width={m.width} height={m.height} aria-label={m.prompt} style={{ aspectRatio: `${m.width}/${m.height}` }} />;
}
const clock = (s: number) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}`;
export function Sound({ m, start = false }: { m: ImageInfo; start?: boolean }) {
  const { url, bad } = useClip(m.path);
  const a = useRef<HTMLAudioElement>(null);
  const [on, setOn] = useState(false);
  const [at, setAt] = useState(0);
  // First the speaker, then the sound, or the beginning comes out of the wrong one.
  useEffect(() => {
    if (!url || !a.current) return;
    const p = a.current;
    void playThrough(p, settings.value?.sound.speaker ?? null).then(() => { if (start && p.isConnected) p.play().catch(() => {}); });
  }, [url]);
  if (bad) return <Gone />;
  const toggle = () => { const p = a.current!; if (p.paused) p.play().catch(() => toast("This recording cannot be played here. Save a copy and open it in another player.", true)); else p.pause(); };
  return (
    <div class="sound">
      <audio ref={a} src={url} preload="auto" onPlay={() => setOn(true)} onPause={() => setOn(false)} onTimeUpdate={(e) => setAt(e.currentTarget.currentTime)} />
      <button type="button" class="go" disabled={!url} aria-label={on ? "Pause" : "Play"} onClick={toggle}><Icon name={on ? "pause" : "play"} /></button>
      <input type="range" min={0} max={m.seconds} step={0.1} value={at} aria-label="Position" style={{ "--at": `${(100 * at) / (m.seconds || 1)}%` }} onInput={(e) => { a.current!.currentTime = Number(e.currentTarget.value); setAt(a.current!.currentTime); }} />
      <span>{m.seconds < 2 ? `${m.seconds.toFixed(1)} seconds` : `${clock(at)} / ${clock(m.seconds)}`}</span>
    </div>
  );
}
export const MediaBar = ({ m }: { m: ImageInfo }) => (
  <div class="media-bar">
    <Button small kind="quiet" icon="down" onClick={() => void keep(m)}>Save a copy</Button>
    <Button small kind="quiet" icon="folder" onClick={() => void act("show_path", { path: m.path })}>Show in folder</Button>
  </div>
);

export function Viewer({ image, onClose }: { image: ImageInfo; onClose: () => void }) {
  const word = WORD[image.kind];
  const [move, setMove] = useState<string | null>(null);
  const film = byId(overview.value!.inUse.video);
  const mover = film?.image?.fromPicture ? film : installed.value.find((m) => m.image?.fromPicture);
  const start = (label: string, requests: object[]) => { page.value = "library"; onClose(); void make(label, requests); };
  const more = () => {
    const m = installed.value.find((x) => x.name === image.model && x.roles.includes("image"));
    start("More like this", Array.from({ length: 4 }, () => ({ prompt: image.prompt, negative: image.negative, width: image.width, height: image.height, steps: m ? image.steps : 0, model: m?.id ?? null })));
  };
  const animate = () => start("Making it move", [{ prompt: move!.trim(), video: true, start: image.path, model: mover!.id, ...(image.height > image.width ? { width: mover!.image!.height, height: mover!.image!.width } : {}) }]);
  return (
    <Dialog title={word[0].toUpperCase() + word.slice(1)} wide onClose={onClose}>
      <div class="viewer">
        {image.kind === "image" ? <img src={src(image.path)} alt={image.prompt} /> : image.kind === "video" ? <Film m={image} loud /> : <Sound m={image} />}
        <div class="viewer-info">
          <p class="selectable">{image.prompt}</p>
          <dl>
            <dt>Model</dt><dd>{image.model}</dd>
            {image.kind !== "audio" && <><dt>Size</dt><dd>{image.width} x {image.height}</dd><dt>Steps</dt><dd>{image.steps}</dd><dt>Seed</dt><dd class="selectable">{image.seed}</dd></>}
            {image.kind !== "image" && <><dt>Length</dt><dd>{image.seconds.toFixed(1)} seconds</dd></>}
          </dl>
          <Button kind="primary" icon="down" onClick={() => void keep(image)}>Save a copy</Button>
          {image.kind === "image" && <Button icon="images" disabled={!!waiting.value} onClick={more}>Four more like this</Button>}
          {image.kind === "image" && mover && (move === null
            ? <Button icon="video" disabled={!!waiting.value} onClick={() => setMove("")}>Make it move</Button>
            : <form class="f" onSubmit={(e) => { e.preventDefault(); if (move.trim()) animate(); }}>
                <span>What should happen?</span>
                <textarea rows={3} autofocus value={move} onInput={(e) => setMove(e.currentTarget.value)} placeholder="The boat drifts closer, waves roll" />
                <Button kind="primary" type="submit" disabled={!move.trim()}>Make a video</Button>
                <small class="hint">{mover.files.some((f) => f.kind === "sound") ? "With sound" : "Silent"}, up to 5 seconds. This takes several minutes.</small>
              </form>)}
          {image.kind === "image" && <Button icon="retry" onClick={() => { set({ prompt: image.prompt, negative: image.negative, seed: String(image.seed), shape: image.width > image.height ? "wide" : image.width < image.height ? "tall" : "square" }); showForm.value = true; page.value = "library"; onClose(); }}>Use these settings</Button>}
          <Button icon="copy" onClick={() => void copy(image.prompt)}>{image.kind === "audio" ? "Copy words" : "Copy description"}</Button>
          <Button icon="folder" onClick={() => void act("show_path", { path: image.path })}>Show in folder</Button>
          <Button kind="quiet" icon="trash" onClick={() => confirm(`Delete this ${word}?`, "The file will be removed from your PC.", `Delete ${word}`, async () => { await act("delete_image", { path: image.path }); await loadPictures(); onClose(); })}>Delete</Button>
        </div>
      </div>
    </Dialog>
  );
}

const showForm = signal(false);
const show = signal<"all" | ImageInfo["kind"]>("all");
const find = signal("");

function Sounds({ onClose }: { onClose: () => void }) {
  const [last, setLast] = useState<ImageInfo | null>(null);
  const go = async (kind: string) => {
    const r = await act<ImageInfo>("make_sound", { kind });
    if (r) setLast(r);
  };
  return (
    <Dialog title="Game sounds" onClose={onClose}>
      <p>Short retro sounds for games. Each press makes a slightly different one and keeps it in the Library.</p>
      <div class="kinds">{SOUNDS.map((k) => <Button onClick={() => void go(k)}>{k[0].toUpperCase() + k.slice(1)}</Button>)}</div>
      {last && <><Sound key={last.path} m={last} start /><MediaBar m={last} /></>}
    </Dialog>
  );
}

export function LibraryPage() {
  const f = form.value;
  const o = overview.value!;
  const [view, setView] = useState<ImageInfo | null>(null);
  const [sounds, setSounds] = useState(false);
  const list = installed.value.filter((m) => m.roles.includes("image"));
  const m = byId(f.model) ?? byId(o.inUse.image);
  useEffect(() => void loadPictures(), []);

  const go = async () => {
    if (!f.prompt.trim()) return;
    const d = m?.image?.width || 1024;
    const [w, h] = f.shape === "square" ? [d, d] : f.shape === "wide" ? [d * 1.1875, d * 0.8125] : [d * 0.8125, d * 1.1875];
    const seed = /^\d+$/.test(f.seed) ? Number(f.seed) : null;
    await make("Drawing", [{ prompt: f.prompt, negative: f.negative, width: Math.round(w), height: Math.round(h), steps: f.steps, seed, model: m?.id ?? null }]);
  };
  const d = drawing.value;

  const q = find.value.trim().toLowerCase();
  const all = pictures.value.filter((p) => (show.value === "all" || p.kind === show.value) && p.prompt.toLowerCase().includes(q));
  const none = { all: "Pictures, videos and recordings you ask for in a chat are kept here.", image: "No pictures yet. Ask for one in a chat.", video: "No videos yet. Ask for one in a chat.", audio: "No recordings yet. Ask to hear something in a chat." }[show.value];

  return (
    <div class={`page library${showForm.value ? " with-form" : ""}`}>
      <header class="page-head">
        <h1>Library</h1>
        <Choice label="Show" value={show.value} onChange={(v) => (show.value = v)} options={[{ value: "all", label: "All" }, { value: "image", label: "Pictures" }, { value: "video", label: "Videos" }, { value: "audio", label: "Audio" }]} />
        <input type="search" aria-label="Search the library" placeholder="Search" value={find.value} onInput={(e) => (find.value = e.currentTarget.value)} />
        <Button small icon="speech" onClick={() => setSounds(true)}>Game sounds</Button>
        <Button small icon="settings" aria-expanded={showForm.value} onClick={() => (showForm.value = !showForm.value)}>Draw with exact settings</Button>
      </header>
      {showForm.value && <form class="draw" onSubmit={(e) => { e.preventDefault(); void go(); }}>
        {list.length === 0 ? (
          <div class="empty-models"><p>You need a picture model first.</p><Button kind="primary" onClick={() => (page.value = "models")}>Choose a picture model</Button></div>
        ) : (
          <>
            <label class="f"><span>Describe the picture</span>
              <textarea rows={5} value={f.prompt} onInput={(e) => set({ prompt: e.currentTarget.value })} onKeyDown={(e) => { if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) { e.preventDefault(); void go(); } }} placeholder="Subject, place, style, light" />
            </label>
            <div class="f"><span>Shape</span><Choice label="Shape" value={f.shape} onChange={(shape) => set({ shape })} options={[{ value: "square", label: "Square" }, { value: "wide", label: "Wide" }, { value: "tall", label: "Tall" }]} /></div>
            {list.length > 1 && (
              <label class="f"><span>Model</span><select value={m?.id} onChange={(e) => set({ model: e.currentTarget.value, steps: 0 })}>{list.map((x) => <option value={x.id}>{x.name}</option>)}</select></label>
            )}
            <details>
              <summary>More settings</summary>
              {(m?.image?.cfg ?? 1) > 1 && <label class="f"><span>Leave out</span><input value={f.negative} onInput={(e) => set({ negative: e.currentTarget.value })} placeholder="Things you do not want" /></label>}
              <label class="f"><span>Steps</span><input type="number" min={1} max={100} value={f.steps || m?.image?.steps || 20} onInput={(e) => set({ steps: Number(e.currentTarget.value) })} /></label>
              <label class="f"><span>Seed</span><input inputMode="numeric" value={f.seed} onInput={(e) => set({ seed: e.currentTarget.value.replace(/\D/g, "") })} placeholder="Random" /></label>
              <p class="hint">The same seed and description give the same picture.</p>
            </details>
            <Button kind="primary" type="submit" disabled={!!waiting.value || !f.prompt.trim()} title="Ctrl+Enter">Draw</Button>
          </>
        )}
      </form>}
      <section class="gallery" aria-label="What you have made">
        {waiting.value && (
          <div class="drawing" role="status">
            <Meter value={d ? d.step / d.steps : 0} label={waiting.value} />
            <span>{waiting.value}. {d && d.step > 0 ? `Step ${d.step} of ${d.steps}` : "Getting the model ready"}</span>
            <Button small onClick={() => { stopped = true; void act("stop_drawing"); }}>Stop</Button>
          </div>
        )}
        {all.length === 0 ? <p class="none">{q ? "Nothing here matches that." : none}</p> : all.map((p) => (
          <button type="button" key={p.path} onClick={() => setView(p)} aria-label={p.prompt}
            onMouseEnter={(e) => void e.currentTarget.querySelector("video")?.play().catch(() => {})} onMouseLeave={(e) => e.currentTarget.querySelector("video")?.pause()}>
            {p.kind === "image" ? <img loading="lazy" class="comes" onLoad={(e) => e.currentTarget.classList.add("here")} onError={(e) => e.currentTarget.classList.add("here")} src={src(p.path)} alt="" style={{ aspectRatio: `${p.width}/${p.height}` }} /> : p.kind === "video" ? <Film m={p} controls={false} /> : <div class="said"><Icon name="speech" /><span>{p.prompt}</span><small>{p.seconds.toFixed(1)} seconds</small></div>}
          </button>
        ))}
      </section>
      {sounds && <Sounds onClose={() => setSounds(false)} />}
      {view && <Viewer image={view} onClose={() => setView(null)} />}
    </div>
  );
}

