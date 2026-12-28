import { persona, system, type Profile } from "./profiles";
import { computed, signal } from "@preact/signals";
import { drawn, type Said } from "./client";

/** Models that run on the phone itself. The Android side does the work, see mobile/app. */

export interface Specs { name: string; android: string; chip: string; graphics: string; cores: number; mhz: number; ram: number; ramFree: number; bits64: boolean; quick: boolean }
export type Coming = { name: string; state: "loading" | "waiting" | "wifi" | "checking" | "failed"; done: number; total: number; why?: string };
interface Shelf { files: Record<string, number>; coming: Coming[]; free: number }
export interface File { name: string; repo: string; at: string; path: string; size: number; sha: string }
export type Job = "chat" | "picture";
export interface Model {
  id: string; name: string; maker: string; job: Job; text: string; license: string; files: File[];
  /** Gigabytes of memory in a phone that runs it well, and that runs it at all. */
  well: number; least: number;
  sees?: boolean; thinks?: boolean; graphics?: boolean; coder?: boolean;
  filling?: number; steps?: number;
  /** From 1 to 99, where the size of the model says nothing. */
  quality?: number;
  /** Small or made for speed. */
  quick?: boolean;
  /** Only for the AI chip of a phone, and of which. */
  ai?: boolean; chip?: string;
  /** How much it can read at once, when that is less than usual. */
  room?: number;
  /** Found on Hugging Face by the person. */
  own?: boolean;
}
export type Chip = "processor" | "graphics" | "ai";
export type Fit = "great" | "slow" | "no";

export type Event =
  | { type: "step"; job: string; part: "wake" | "read" | "load" | "draw" | "finish" | "tune"; step?: number; of?: number }
  | { type: "text"; job: string; text: string; thinking: string }
  | { type: "end"; job: string; error?: string; text?: string; thinking?: string; cut?: boolean; speed?: number; chip?: Chip; cores?: number; wait?: number; made?: string; millis?: number }
  | { type: "gone"; job: string }
  | { type: "near"; ask: string; status?: number; text?: string; error?: string }
  | { type: "scanned"; text?: string; error?: string }
  | { type: "heard" | "trouble"; text: string }
  | { type: "quiet"; ok: boolean }
  | { type: "voices"; list?: Speaker[]; error?: string }
  | { type: "fish"; error?: string }
  | { type: "update"; state: "none" | "found" | "allow" | "loading" | "installing" | "failed"; text: string; percent: number }
  | { type: "found"; ask: string; list?: Found[]; more?: boolean; error?: string };
/** A voice of Fish Audio. */
export interface Found { id: string; name: string; tags: string[]; sample: string }
/** A voice in the ElevenLabs account of the person. */
export interface Speaker { id: string; name: string; own: boolean }

declare global {
  interface Window {
    LumusPhone?: {
      paste(): string; copy(text: string): void; scan?(): void;
      near?(ask: string, place: string, pin: string, key: string, method: string, path: string, body: string, millis: number): void;
      specs(): string; shelf(): string;
      get(name: string, url: string, size: number, sha: string, title: string, anyNetwork: boolean): void;
      drop(name: string): void; run(json: string): void; forget(name: string): void; keep(name: string, share: boolean): boolean;
      speak(text: string, voice: string): void; hush(): void; listen(): void; preview(html: string): void;
      voice(): string; voiceUse(id: string, name: string): void; voiceForget(): void; voices(key: string): void;
      fishKey(key: string): void; fishForget(): void; fishFind(ask: string, words: string, language: string, page: number, own: boolean): void; sample(url: string): void;
      update(): string; updateAuto(on: boolean): void; updateLook(now: boolean): void;
      assist(json: string): void; assistant(): boolean; assistantSettings(): void; assistantTry(): void;
    };
    lumusLink?: (link: string) => void;
    lumusBack?: () => boolean;
    lumusTalk?: (turns: { user: boolean; text: string }[], as: string) => void;
    lumusEvent?: (e: Event) => void;
  }
}

const file = (name: string, repo: string, at: string, path: string, size: number, sha: string): File => ({ name, repo, at, path, size, sha });
const TINY = file("sd-tiny-decoder.onnx", "FraserB-dev/sdxs-512-dreamshaper-onnx", "3499c53119eb820acad96c0ff7fd4d6e924acade", "vae_decoder/model.onnx", 2476411, "56637f3a6aba783a85b5ae1b1dca88597488925701a01ab6893a519504ba2ca7");

/** Best first for each job. */
export const MODELS: Model[] = [
  {
    id: "gemma-4-e4b", name: "Gemma 4 E4B", maker: "Google", job: "chat", license: "Apache 2.0", well: 12, least: 8, sees: true, thinks: true, graphics: true,
    text: "The best one here for talking and for questions about photos.",
    files: [file("gemma-4-E4B-it.litertlm", "litert-community/gemma-4-E4B-it-litert-lm", "b36a48015f01c40eb6f973fc4dd3b7e67d1f734e", "gemma-4-E4B-it.litertlm", 3486040064, "5fe10535721076d52470ace26f54952b1648fbbaf5e56f707e5432a74dc5bd1d")],
  },
  {
    id: "gemma-4-e2b-g5", name: "Gemma 4 E2B for Tensor G5", maker: "Google", job: "chat", license: "Apache 2.0", well: 8, least: 8, thinks: true, ai: true, chip: "Tensor G5", quick: true,
    text: "Runs on the AI chip of this phone, so it starts to answer sooner. Text only. New here and not tested by us on a real phone.",
    files: [file("gemma-4-E2B-it_Google_Tensor_G5.litertlm", "litert-community/gemma-4-E2B-it-litert-lm", "c6a1202a829ddd234650c1adaebfa7215c935c8b", "gemma-4-E2B-it_Google_Tensor_G5.litertlm", 3206299658, "72d056066f34362adcecf6b76995de67ad899f6f33dfe9079593c1acd2984191")],
  },
  {
    id: "gemma-4-e2b", name: "Gemma 4 E2B", maker: "Google", job: "chat", license: "Apache 2.0", well: 8, least: 6, sees: true, thinks: true, graphics: true, quick: true,
    text: "The one to start with. Quick answers, and it understands photos.",
    files: [file("gemma-4-E2B-it.litertlm", "litert-community/gemma-4-E2B-it-litert-lm", "c6a1202a829ddd234650c1adaebfa7215c935c8b", "gemma-4-E2B-it.litertlm", 2481831936, "3bbd6af6e175fec302cf1a0ebbbf13a0dd15a446215e20abec980042d9f27415")],
  },
  {
    id: "qwen3.5-4b", name: "Qwen3.5 4B", maker: "Alibaba", job: "chat", license: "Apache 2.0", well: 12, least: 8, thinks: true, coder: true,
    text: "Stronger at code and small games, and slower. Text only.",
    files: [file("Qwen3.5-4B_mixed_int4.litertlm", "litert-community/Qwen3.5-4B", "598393e9548d831df216fe6b528be305769f1119", "Qwen3.5-4B_mixed_int4.litertlm", 2754166784, "878e5d1926ecc4930e24c62de43a7038edeeb0c57446231086b139892984a5fd")],
  },
  {
    id: "lfm3-1.7b", name: "LFM3 1.7B", maker: "Liquid AI", job: "chat", license: "LFM Open License", well: 6, least: 4, graphics: true, quick: true, room: 2048,
    text: "Good answers for its size. Text only, and it forgets the start of long chats sooner.",
    files: [file("LFM3-1.7B_int4_gpu_ekv2048.litertlm", "litert-community/LFM3-1.7B-LiteRT", "610c5b95ad26cdb0ffbc3de020f9abb16f754f07", "LFM3-1.7B_int4_gpu_ekv2048.litertlm", 989282304, "b78c1171786072fe6a820df196392b7823822ab6206bb8df4113051642ecf7a0")],
  },
  {
    id: "lfm2.5-1.2b", name: "LFM2.5 1.2B", maker: "Liquid AI", job: "chat", license: "LFM Open License", well: 4, least: 3, graphics: true, quick: true,
    text: "Quicker still, for everyday questions. Text only.",
    files: [file("LFM2.5-1.2B-Instruct_int4_gpu.litertlm", "litert-community/LFM2.5-1.2B-Instruct", "67763498b4299e912a83984906c3a7f54e5256ef", "LFM2.5-1.2B-Instruct_int4_gpu.litertlm", 736220768, "8d3a4d73e121166ad377e9c51148d38ee383c223661f4219e01f22a0fe1d4a1a")],
  },
  {
    id: "lfm2.5-350m", name: "LFM2.5 350M", maker: "Liquid AI", job: "chat", license: "LFM Open License", well: 3, least: 2, graphics: true, quick: true,
    text: "The quickest one. Fine for short and simple things, and often wrong about facts.",
    files: [file("LFM2.5-350M_int8_v0200.litertlm", "litert-community/LFM2.5-350M", "3eddf61cdbeec9a2a22776039e52e86f7c637b61", "LFM2.5-350M_int8_v0200.litertlm", 406388736, "86ec4d2d36b3a3b982fc90ff7a95b673f85444d6cfc70d926320d9e460b66d53")],
  },
  {
    id: "qwen3.5-0.8b", name: "Qwen3.5 0.8B", maker: "Alibaba", job: "chat", license: "Apache 2.0", well: 4, least: 3, sees: true,
    text: "Small enough for older phones. It makes more mistakes.",
    files: [file("Qwen3.5-0.8B-VL_int8.litertlm", "litert-community/Qwen3.5-0.8B", "c35e1d1b0a855f085b3ddd970061b0a409293c47", "Qwen3.5-0.8B-VL_int8.litertlm", 1303724032, "7413f51eafb82e7cf0b707fa506eddfc76c10433b26fa8f0dc2f051970d2feb5")],
  },
  {
    id: "sdxs", name: "SDXS DreamShaper", maker: "IDKiro", job: "picture", license: "OpenRAIL++", well: 8, least: 6, filling: 49407, steps: 1, quality: 40,
    text: "The quick one. Draws in a single step.",
    files: [
      file("sdxs-text.onnx", TINY.repo, TINY.at, "text_encoder/model.onnx", 246307621, "fc1e701fcb8b2c880a9944381b22ad997297a5b63e1bf5cbe64b4ffe744615ca"),
      file("sdxs-unet.onnx", TINY.repo, TINY.at, "unet/model.onnx", 631766742, "dc12fc91a6db6afc69d9309f08b6cfb65eda681ff3d9bb068f33b864eef7295e"),
      TINY,
    ],
  },
  {
    id: "sd-turbo", name: "SD Turbo", maker: "Stability AI", job: "picture", license: "Stability community licence", well: 8, least: 6, filling: 0, steps: 3, quality: 50,
    text: "More natural light and shapes, in three steps. Takes several times as long.",
    files: [
      file("sd-turbo-text.onnx", "Younicorn/sd-turbo-ONNX", "3b71040a97eafd002705827e5b191a239a292970", "onnx/text_encoder_q8.onnx", 342318320, "701c57714bc56de485d9bc662349865c0f75928bfa62101501a8fc84a9171817"),
      // The first of these two looks for the second under this very name.
      file("unet_q8.onnx", "Younicorn/sd-turbo-ONNX", "3b71040a97eafd002705827e5b191a239a292970", "onnx/unet_q8.onnx", 2597117, "e67f891d7474fbb5c55fe7f94ca95ffdd7d0c068d3829b6fe58540b915bd1b46"),
      file("unet_q8.onnx_data", "Younicorn/sd-turbo-ONNX", "3b71040a97eafd002705827e5b191a239a292970", "onnx/unet_q8.onnx_data", 867242240, "611ff5910a26ac9862e89a3789481cceee9caeafb7454d7a07612ae2fd53a1da"),
      TINY,
    ],
  },
];

export const phone = window.LumusPhone;
/** Whether the Android app around this page can run models. */
export const able = !!phone && "run" in phone;
export const specs: Specs | null = able ? JSON.parse(phone!.specs()) : null;

export const size = (m: Model) => m.files.reduce((n, f) => n + f.size, 0);
/** Phones keep part of their memory for themselves, so 7.4 GB seen from here is a phone sold with 8. */
export const ramOf = (s: Specs) => [2, 3, 4, 6, 8, 12, 16, 18, 24, 32].find((g) => s.ram / 2 ** 30 <= g) ?? Math.round(s.ram / 2 ** 30);
export function fit(m: Model, s: Specs): Fit {
  const ram = ramOf(s);
  if (!s.bits64 || ram < m.least || (m.chip && !s.chip.includes(m.chip))) return "no";
  return ram >= m.well && s.quick ? "great" : "slow";
}
/** The best model for each job that runs well, or else the smallest that runs at all. */
export function advise(s: Specs): Model[] {
  return (["chat", "picture"] as Job[]).flatMap((job) => {
    const all = MODELS.filter((m) => m.job === job && !m.coder && !m.ai);
    const pick = all.find((m) => fit(m, s) === "great") ?? all.filter((m) => fit(m, s) === "slow").sort((a, b) => size(a) - size(b))[0];
    return pick ? [pick] : [];
  });
}

export const shelf = signal<Shelf>(able ? JSON.parse(phone!.shelf()) : { files: {}, coming: [], free: 0 });
let timer = 0;
export function look() {
  if (!able) return;
  clearTimeout(timer);
  shelf.value = JSON.parse(phone!.shelf());
  if (shelf.value.coming.some((c) => c.state !== "failed")) timer = window.setTimeout(look, 1000);
}
export const have = (m: Model) => m.files.every((f) => f.name in shelf.value.files);
/** Models the person found on Hugging Face. */
export const added = signal<Model[]>(JSON.parse(localStorage.getItem("added") ?? "[]"));
function keepAdded(all: Model[]) {
  added.value = all;
  localStorage.setItem("added", JSON.stringify(all));
}
/** Without those made for the chip of another phone. */
export const all = computed(() => [...MODELS.filter((m) => !m.chip || !!specs?.chip.includes(m.chip)), ...added.value]);
export const mine = computed(() => all.value.filter(have));
/** One line for all files of a model. */
export function coming(m: Model): Coming | null {
  const c = shelf.value.coming.filter((x) => m.files.some((f) => f.name === x.name));
  if (!c.length || have(m)) return null;
  const done = m.files.reduce((n, f) => n + (f.name in shelf.value.files ? f.size : (c.find((x) => x.name === f.name)?.done ?? 0)), 0);
  const worst = c.find((x) => x.state === "failed") ?? c.find((x) => x.state === "loading") ?? c[0];
  return { ...worst, name: m.name, done, total: size(m) };
}
export function get(m: Model, anyNetwork: boolean) {
  if (m.own && !added.value.some((x) => x.id === m.id)) keepAdded([...added.value, m]);
  for (const f of m.files) phone!.get(f.name, `https://huggingface.co/${f.repo}/resolve/${f.at}/${f.path.split("/").map(encodeURIComponent).join("/")}`, f.size, f.sha, m.name, anyNetwork);
  look();
}
export function drop(m: Model) {
  // Another model may still need a part they share.
  const others = all.value.filter((x) => x.id !== m.id && (have(x) || coming(x)));
  for (const f of m.files) if (!others.some((x) => x.files.some((y) => y.name === f.name))) phone!.drop(f.name);
  if (m.own) keepAdded(added.value.filter((x) => x.id !== m.id));
  look();
}

const stored = (k: string) => localStorage.getItem(k);
/** The chosen model for each job. "far" is the remote graphics card. */
export const chosen = signal<{ chat: string | null; picture: string | null }>({ chat: stored("chat"), picture: stored("picture") });
export function choose(job: Job, id: string) {
  chosen.value = { ...chosen.value, [job]: id };
  localStorage.setItem(job, id);
}
export const using = (job: Job) => {
  const all = mine.value.filter((m) => m.job === job);
  return all.find((m) => m.id === chosen.value[job]) ?? all[0];
};
/** Words a second, measured on this phone. */
export const speeds = signal<Record<string, number>>(JSON.parse(stored("speeds") ?? "{}"));
export function measured(id: string, words: number) {
  speeds.value = { ...speeds.value, [id]: Math.round(words * 10) / 10 };
  localStorage.setItem("speeds", JSON.stringify(speeds.value));
}

/** Which chip a model ran on the last time, and the seconds until its first word. */
export const runs = signal<Record<string, { chip: Chip; wait: number }>>(JSON.parse(stored("runs") ?? "{}"));
export function ran(id: string, chip: Chip, wait: number) {
  runs.value = { ...runs.value, [id]: { chip, wait: Math.round(wait / 100) / 10 } };
  localStorage.setItem("runs", JSON.stringify(runs.value));
}

const listeners = new Map<string, (e: Event) => void>();
/** What a chat model takes up in the end: the engine keeps a prepared copy beside it. */
export const room = (m: Model) => size(m) * (m.job === "chat" ? 1.6 : 1.02);
export const others = new Set<(e: Event) => void>();
window.lumusEvent = (e) => {
  if ("job" in e) listeners.get(e.job)?.(e);
  else for (const f of others) f(e);
};

export class Trouble extends Error {}
const WHY: Record<string, string> = {
  MEMORY: "The phone ran out of memory. Close other apps and try again, or use a smaller model.",
  FULL: "This chat has got too long for the model. Start a new one.",
  TUNE: "The model gave no answer that could be timed.",
  CHIP: "This model does not start on the AI chip of this phone. Pick another one under Models.",
  BUSY: "The model is still working on something else. Wait for it or stop it first.",
};
type End = Extract<Event, { type: "end" }>;
function follow(job: string, on: (e: Event) => void, stop: AbortSignal, begin: object): Promise<End> {
  return new Promise((ok, no) => {
    const quit = () => phone!.run(JSON.stringify({ do: "stop", job }));
    stop.addEventListener("abort", quit);
    listeners.set(job, (e) => {
      if (e.type !== "end" && e.type !== "gone") return on(e);
      listeners.delete(job);
      stop.removeEventListener("abort", quit);
      if (e.type === "gone") no(new Trouble("The answer was lost when the app closed. Try again."));
      else if (e.error) no(new Trouble(WHY[e.error] ?? `This did not work: ${e.error}`));
      else ok(e);
    });
    phone!.run(JSON.stringify(begin));
  });
}

const PLAIN = "You are Lumus, a helpful assistant in a phone app. Answer clearly and to the point, in the language of the user.";
const SYSTEM = PLAIN + " Use Markdown where it helps. When asked for a game, a tool or a web page, write one complete HTML file with its styles and scripts inside, made for touch, without anything from the internet.";
/** The smallest models answer everything with a web page once their instructions mention one. */
const guide = (m: Model) => (m.files[0].size < 1.2e9 ? PLAIN : SYSTEM);
const ROOM = 4096;
/** The newest messages that leave the model space for an answer. */
export function turns(all: Said[], sees: boolean, most = ROOM) {
  let room = most * 0.6;
  const out: { user: boolean; text: string; image: string | null }[] = [];
  for (let n = all.length - 1; n >= 0; n--) {
    const m = all[n];
    const image = sees && m.image ? m.image : null;
    const text = drawn(m);
    room -= text.length / 3 + (image ? 300 : 0) + 8;
    if (room < 0 && out.length) break;
    if (!text && !image) continue;
    out.unshift({ user: m.role === "user", text, image });
  }
  while (out.length > 1 && !out[0].user) out.shift();
  return out;
}

/** What the Android side has to know about a model. */
const kind = (m: Model) => ({ file: m.files[0].name, sees: !!m.sees, ai: !!m.ai, graphics: !!m.graphics && localStorage.getItem("graphics") !== "0", room: m.room ?? ROOM });
/** Gets a model into memory and has it read what was said so far, while the person still writes. */
export const warm = (m: Model, all: Said[], as: Profile, rules: string, think: boolean) =>
  phone!.run(JSON.stringify({ do: "warm", model: kind(m), system: system(guide(m), as, rules), turns: all.length ? turns(all, !!m.sees, m.room) : [], think: think && !!m.thinks }));
export const say = (job: string, m: Model, all: Said[], as: Profile, rules: string, think: boolean, on: (e: Event) => void, stop: AbortSignal) =>
  follow(job, on, stop, { do: "say", job, model: kind(m), system: system(guide(m), as, rules), turns: turns(all, !!m.sees, m.room), think: think && !!m.thinks });
/** Times every way the model can run on this phone and keeps the quickest. */
export const tune = (m: Model, on: (e: Event) => void, stop: AbortSignal) => {
  const job = crypto.randomUUID();
  return follow(job, on, stop, { do: "tune", job, model: kind(m), turns: [] });
};
/** Goes on listening to work that was begun before the page was opened anew. */
export const again = (job: string, on: (e: Event) => void, stop: AbortSignal) => follow(job, on, stop, { do: "look", job });
export function draw(job: string, m: Model, prompt: string, on: (e: Event) => void, stop: AbortSignal) {
  const [text, picture] = m.files.map((f) => f.name);
  const seed = Math.floor(Math.random() * 2 ** 31);
  return follow(job, on, stop, { do: "draw", job, kind: { text, picture, pixels: TINY.name, filling: m.filling, steps: m.steps }, prompt, seed });
}

/** Which services have a key, and the voice picked in Settings. */
export interface Voicing { key: boolean; fish: boolean; id: string; name: string }
export const voicing = signal<Voicing>(phone && "voice" in phone ? JSON.parse(phone.voice()) : { key: false, fish: false, id: "", name: "" });
export const heard = () => (voicing.value = JSON.parse(phone!.voice()));

/** What is known about a new version of the app. */
export const update = signal<(Event & { type: "update" }) | null>(null);
/** Why a chosen voice did not read, until one does. */
export const mute = signal("");

/** The voices of the ElevenLabs account, once they were asked for. */
export const speakers = signal<Speaker[] | null>(null);

/** Tells the assistant which model and instructions to use, as it runs without this page. */
export const assist = (m: Model | undefined, as: Profile, rules: string) =>
  phone!.assist(JSON.stringify({ model: m ? kind(m) : null, as: as.id, name: as.name, persona: persona(as), voice: as.voice, rules }));

/** What to draw, when a message asks for a picture. */
export function wish(text: string): string | null {
  const t = text.trim();
  const m = t.match(/^(?:(?:please|can you|could you|now)[ ,]+)*(?:draw|paint|sketch|illustrate)\s+(?:me\s+)?(.+)$/is)
    ?? t.match(/^(?:(?:please|can you|could you|now)[ ,]+)*(?:make|create|generate|give|show)\s+(?:me\s+)?(?:an?\s+|another\s+)?(?:[\w-]+\s+){0,2}?(?:picture|image|photo|drawing|painting|illustration|wallpaper)\s+(?:of|with|showing|where)\s+(.+)$/is);
  // "Draw a conclusion" and diagrams made of text are for the chat model.
  if (!m || /^(?:an?\s+|the\s+|up\s+|some\s+|your\s+)*(?:conclusions?|comparisons?|parallels?|distinctions?|lines? between|attention|inspiration|diagram|chart|graph|table|ascii|svg)\b/i.test(m[1])) return null;
  return m[1].replace(/[?.!\s]+$/, "") || null;
}
/** The last web page in an answer, if it has one that is finished. */
export const pageIn = (text: string) => [...text.matchAll(/```html?\s*\n([\s\S]*?)```/gi)].at(-1)?.[1] ?? null;
/** Without the signs that make no sense out loud. */
export const spoken = (text: string) => text.replace(/```[\s\S]*?(```|$)/g, " ").replace(/\[([^\]]*)\]\([^)]*\)/g, "$1").replace(/^[#>\-*\s]+/gm, "").replace(/[*_`]/g, "").trim();
export const gb = (n: number) => (n >= 1e9 ? `${(n / 1e9).toFixed(1)} GB` : `${Math.round(n / 1e6)} MB`);
