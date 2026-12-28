import "./live.css";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { wav } from "../wav";
import { Ring, type Mood } from "./ring";
import { Finder, RATE } from "./speech";

type Now =
  | { kind: "open" | "close" | "hush" }
  | { kind: "state"; state: "listening" | "thinking" | "acting" }
  | { kind: "heard" | "doing" | "trouble"; text: string }
  | { kind: "say"; text: string; wav: string | null }
  | { kind: "mark"; x: number; y: number }
  | { kind: "ask"; id: string; question: string; detail: string; click: boolean }
  | { kind: "answered"; id: string };

/** Goes to sleep when nobody says anything for this long. */
const ALONE = 30_000;
const $ = (id: string) => document.getElementById(id)!;
const ring = new Ring($("ring") as HTMLCanvasElement, matchMedia("(prefers-reduced-motion: reduce)").matches);

let open = false;
let wake = false;
let state: "listening" | "thinking" | "acting" = "listening";
let asked: string | null = null;
let active = 0;

// What it says.
let out: AudioContext | null = null;
let volume: GainNode;
let meter: AnalyserNode;
let playing: AudioBufferSourceNode | null = null;
let line: { text: string; wav: string | null }[] = [];
let round = 0;
let ended = 0;
const speaking = () => playing !== null || line.length > 0;

async function next() {
  if (playing || !line.length) return;
  const mine = round;
  const now = line[0];
  $("said").textContent = now.text;
  if (!now.wav) {
    line.shift();
    return void next();
  }
  if (!out) {
    out = new AudioContext();
    volume = out.createGain();
    meter = out.createAnalyser();
    meter.fftSize = 512;
    volume.connect(meter).connect(out.destination);
  }
  const src = out.createBufferSource();
  playing = src;
  try {
    const b = Uint8Array.from(atob(now.wav), (c) => c.charCodeAt(0));
    src.buffer = await out.decodeAudioData(b.buffer);
    if (mine !== round) return;
  } catch (e) {
    console.error(e);
    if (mine === round) { playing = null; line.shift(); void next(); }
    return;
  }
  src.connect(volume);
  src.onended = () => {
    if (mine !== round) return;
    playing = null;
    line.shift();
    ended = active = performance.now();
    void next();
  };
  src.start();
}
function hush() {
  round++;
  line = [];
  const p = playing;
  playing = null;
  if (p) { try { p.stop(); } catch { /* it had not started */ } ended = performance.now(); }
  loudness(1);
}
function loudness(v: number) {
  if (out) volume.gain.setTargetAtTime(v, out.currentTime, 0.04);
}
const samples = new Float32Array(512);
function voiceLevel() {
  if (!playing || !out) return 0;
  meter.getFloatTimeDomainData(samples);
  let sum = 0;
  for (const s of samples) sum += s * s;
  return Math.min(1, Math.sqrt(sum / samples.length) * 5);
}

// What it hears.
let mic: { stream: MediaStream; ctx: AudioContext } | null = null;
let starting = false;
const finder = new Finder();
let work: Promise<void> = Promise.resolve();
async function listen() {
  if (mic || starting) return;
  starting = true;
  try {
    const stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true } });
    const ctx = new AudioContext({ sampleRate: RATE });
    await ctx.audioWorklet.addModule("/ear.js");
    const ear = new AudioWorkletNode(ctx, "ear", { numberOfOutputs: 0 });
    ear.port.onmessage = (e: MessageEvent<Float32Array>) => piece(e.data);
    ctx.createMediaStreamSource(stream).connect(ear);
    // An unplugged headset ends the sound. The next one is used right away.
    stream.getAudioTracks()[0].onended = () => { deaf(); if (open || wake) setTimeout(() => void listen(), 1500); };
    mic = { stream, ctx };
    if (!open && !wake) deaf();
  } catch (e) {
    console.error(e);
    trouble("The microphone cannot be used. Allow it in Windows under Privacy, Microphone, and check that one is plugged in.");
  } finally {
    starting = false;
  }
}
function deaf() {
  if (!mic) return;
  for (const t of mic.stream.getTracks()) t.stop();
  void mic.ctx.close();
  mic = null;
}
function piece(p: Float32Array) {
  // Rooms echo, so its voice counts for a moment longer than it plays.
  const found = finder.add(p, speaking() || performance.now() - ended < 350);
  if (!found) return;
  if (open) active = performance.now();
  if (found.type === "sure" && speaking()) loudness(0.18);
  if (found.type === "nothing") loudness(1);
  if (found.type !== "end") return;
  const { sound, over } = found;
  work = work.then(async () => {
    try {
      const meant = await invoke<boolean>("live_heard", { wav: wav(sound), over });
      if (!meant) loudness(1);
    } catch (e) {
      loudness(1);
      if (open) trouble(String(e));
    }
  });
}

// What it shows.
let quiet: ReturnType<typeof setTimeout> | undefined;
function trouble(text: string) {
  $("doing").textContent = text;
  $("doing").classList.add("bad");
  clearTimeout(quiet);
  quiet = setTimeout(() => { $("doing").textContent = ""; $("doing").classList.remove("bad"); }, 9000);
}
function card(q: Extract<Now, { kind: "ask" }> | null) {
  asked = q?.id ?? null;
  $("card").hidden = !q;
  document.body.classList.toggle("asking", !!q);
  if (!q) return;
  $("question").textContent = q.question;
  $("detail").textContent = q.detail;
  $("how").textContent = q.click ? "This one needs a click." : "Say yes or no, or click.";
}
const answer = (yes: boolean) => { if (asked) void invoke("live_answer", { id: asked, yes }); };
// A click only counts when a person made it.
$("yes").addEventListener("click", (e) => { if (e.isTrusted) answer(true); });
$("no").addEventListener("click", () => answer(false));

let frame = 0;
function paint(t: number) {
  const mood: Mood = asked ? "asking" : speaking() ? "speaking" : state;
  const level = speaking() ? voiceLevel() : Math.min(1, finder.level * 9);
  if (ring.draw(t, { mood, level, open })) frame = requestAnimationFrame(paint);
  else frame = 0;
}
setInterval(() => {
  if (!open) return;
  if (speaking() || state !== "listening" || asked || finder.hearing) active = performance.now();
  else if (performance.now() - active > ALONE) void invoke("live_close");
}, 1000);

function show(now: Now) {
  switch (now.kind) {
    case "open":
      open = true;
      active = performance.now();
      document.body.classList.add("open");
      for (const id of ["said", "heard", "doing"]) $(id).textContent = "";
      $("said").textContent = "Listening";
      if (!frame) frame = requestAnimationFrame(paint);
      void listen();
      break;
    case "close":
      open = false;
      hush();
      card(null);
      document.body.classList.remove("open");
      if (!wake) deaf();
      setTimeout(() => { if (!open) void invoke("live_gone"); }, 700);
      break;
    case "state":
      state = now.state;
      if (state !== "acting" && !$("doing").classList.contains("bad")) $("doing").textContent = "";
      break;
    case "heard":
      $("heard").textContent = now.text;
      $("said").textContent = "";
      break;
    case "doing":
      $("doing").classList.remove("bad");
      $("doing").textContent = now.text;
      break;
    case "say":
      line.push(now);
      void next();
      break;
    case "hush":
      hush();
      break;
    case "mark":
      void invoke<[number, number]>("live_point", { x: now.x, y: now.y }).then(([x, y]) => ring.mark(x, y));
      break;
    case "ask":
      card(now);
      break;
    case "answered":
      if (asked === now.id) card(null);
      break;
    case "trouble":
      trouble(now.text);
  }
}

const here = getCurrentWebviewWindow();
void (async () => {
  await here.listen<{ what: Now }>("live", (e) => show(e.payload.what));
  await here.listen<boolean>("wake", (e) => {
    wake = e.payload;
    if (wake) void listen();
    else if (!open) deaf();
  });
  wake = await invoke<boolean>("live_ready");
  if (wake) void listen();
})();
