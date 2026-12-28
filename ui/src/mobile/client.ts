import { home, noted, tunnel } from "./note";
import { LUMUS, system, type Profile } from "./profiles";
/** Talks to remote/lumus_remote.py and to Lumus on a PC, see crates/core/src/phones.rs. An answer is collected in pieces, because the tunnel in
 *  between does not pass on streams and a phone drops its connection when the screen goes off. */

export interface Info { model: string; context: number; vision: boolean; gpu: string | null; /** Only from a PC. */ models?: { id: string; name: string; vision: boolean }[] }
/** `url` is empty for a PC that is only reached in its own network. */
export interface Link { url: string; key: string; pc?: Pc }
/** What the phone knows about a PC: how it is recognized and where it was seen. */
export interface Pc { pin: string; lan: string[]; name: string }
export interface Piece { status: number | null; type: string | null; text: string; at: number; done: boolean }
export class Refused extends Error {}

const BAD = "This is not a Lumus link. Copy the whole line that starts with lumus://";
export function parseLink(text: string): Link {
  const m = text.match(/lumus:\/\/connect\?(\S+)/);
  const q = new URLSearchParams(m?.[1] ?? "");
  const key = q.get("key") ?? "";
  const pin = q.get("pin") ?? "";
  if (q.get("v") === "2" && /^[0-9a-f]{64}$/.test(pin) && /^[0-9a-zA-Z]{32,}$/.test(key)) {
    return { url: tunnel(q.get("url")), key, pc: { pin, lan: (q.get("lan") ?? "").split(",").filter(home), name: (q.get("name") ?? "").replace(/[^\w-]/g, "").slice(0, 40) } };
  }
  let u: URL;
  try {
    u = new URL(q.get("url") ?? "");
  } catch {
    throw new Refused(BAD);
  }
  if (!/^[0-9a-zA-Z]{32,}$/.test(key) || u.username || u.password) throw new Refused(BAD);
  // The key and everything that is said go along, so never without encryption.
  if (u.protocol !== "https:" && !(u.protocol === "http:" && u.hostname === "127.0.0.1")) throw new Refused("This link is not encrypted, so Lumus does not use it.");
  return { url: u.origin, key };
}

const pause = (ms: number, stop?: AbortSignal) =>
  new Promise<void>((done) => {
    const end = () => {
      clearTimeout(t);
      document.removeEventListener("visibilitychange", end);
      removeEventListener("online", end);
      stop?.removeEventListener("abort", end);
      done();
    };
    const t = setTimeout(end, ms);
    // Coming back to the app or the network is a good moment to try again at once.
    document.addEventListener("visibilitychange", end);
    addEventListener("online", end);
    stop?.addEventListener("abort", end);
  });

/** Asks a PC in the same network, through the Android side: a page may not talk to a PC that no authority knows. */
let count = 0;
const asked = new Map<string, (e: { status?: number; text?: string; error?: string }) => void>();
export const hearNear = (e: { ask: string; status?: number; text?: string; error?: string }) => { asked.get(e.ask)?.(e); asked.delete(e.ask); };
function near(l: Link, place: string, path: string, init: RequestInit, millis: number, stop?: AbortSignal): Promise<any> {
  return new Promise((ok, no) => {
    const id = `n${++count}`;
    const end = (why: Error) => { asked.delete(id); clearTimeout(t); no(why); };
    const t = setTimeout(() => end(new Error("no answer")), millis + 6000);
    stop?.addEventListener("abort", () => end(new Error("stopped")), { once: true });
    asked.set(id, (e) => {
      clearTimeout(t);
      if (e.error || !e.status) return no(new Error(e.error ?? "no answer"));
      let v: any;
      try { v = JSON.parse(e.text ?? ""); } catch { return no(new Error("unreadable")); }
      if (e.status < 300) return ok(v);
      no(e.status < 500 && typeof v?.error?.message === "string" ? new Refused(v.error.message) : new Error(`answered with ${e.status}`));
    });
    window.LumusPhone!.near!(id, place, l.pc!.pin, l.key, init.method ?? "GET", path, typeof init.body === "string" ? init.body : "", millis);
  });
}

/** The way to a PC that worked last. Empty is the tunnel. */
const ways = new Map<string, string>();
/** Told when a PC was found somewhere else than before. */
export let moved: (l: Link) => void = () => {};
export const onMoved = (f: typeof moved) => (moved = f);

/** Looks for a PC everywhere at once: at its places at home, and at the end of its tunnel. */
async function find(l: Link): Promise<Info & { raw: any }> {
  const pc = l.pc!;
  const tries = (lan: string[], url: string) => [
    ...(window.LumusPhone?.near ? lan.map((p) => near(l, p, "/lumus/info", {}, 6000).then((v) => ({ way: p, v }))) : []),
    // Home is quicker, so it gets a head start.
    ...(url ? [pause(lan.length ? 700 : 0).then(() => plain({ ...l, url }, "/lumus/info", {}, undefined, 12_000)).then((v) => ({ way: "", v }))] : []),
  ];
  const first = async (all: Promise<{ way: string; v: any }>[]) => {
    try {
      return await Promise.any(all);
    } catch (e) {
      // A PC that says no is there, so its words count.
      const said = e instanceof AggregateError && e.errors.find((x) => x instanceof Refused);
      if (said) throw said;
      return null;
    }
  };
  let to = { lan: pc.lan, url: l.url };
  let r = await first(tries(to.lan, to.url));
  if (!r) {
    // The PC got another address since. It leaves the new one in a note that only this phone can read.
    const n = await noted(l.key);
    if (n && (n.url !== l.url || n.lan.some((x) => !pc.lan.includes(x)))) {
      to = n;
      r = await first(tries(n.lan, n.url));
    }
  }
  if (!r) throw new Error("not found");
  ways.set(l.key, r.way);
  const lan = [...new Set([...(r.way ? [r.way] : []), ...(Array.isArray(r.v.lan) ? r.v.lan.filter(home) : []), ...to.lan])].slice(0, 5);
  // One tunnel takes the place of the other. None at all may only mean that it is still opening.
  const url = tunnel(r.v.url) || to.url;
  if (url !== l.url || lan.join() !== pc.lan.join()) moved({ url, key: l.key, pc: { ...pc, lan } });
  return r.v;
}

async function once(l: Link, path: string, init: RequestInit, stop?: AbortSignal): Promise<any> {
  if (!l.pc) return plain(l, path, init, stop);
  if (!ways.has(l.key)) await find(l);
  const way = ways.get(l.key)!;
  try {
    return await (way ? near(l, way, path, init, 40_000, stop) : plain(l, path, init, stop));
  } catch (e) {
    // Perhaps the phone left the house. The next try looks for the PC again.
    if (!(e instanceof Refused) && !stop?.aborted) ways.delete(l.key);
    throw e;
  }
}

async function plain(l: Link, path: string, init: RequestInit, stop?: AbortSignal, most = 40_000): Promise<any> {
  const c = new AbortController();
  const end = () => c.abort();
  const t = setTimeout(end, most);
  if (stop?.aborted) end();
  stop?.addEventListener("abort", end);
  try {
    const r = await fetch(l.url + path, { ...init, cache: "no-store", credentials: "omit", referrerPolicy: "no-referrer", signal: c.signal, headers: { authorization: `Bearer ${l.key}`, ...(init.body ? { "content-type": "application/json" } : {}) } });
    const v = await r.json();
    if (r.ok) return v;
    // Only the program over there answers in this form. Anything else is the tunnel.
    if (r.status < 500 && typeof v?.error?.message === "string") throw new Refused(v.error.message);
    throw new Error(`answered with ${r.status}`);
  } finally {
    clearTimeout(t);
    stop?.removeEventListener("abort", end);
  }
}

export const LOST = "The GPU does not answer. If the notebook has ended, start it again and connect with its new link.";
export const GONE = "Your PC does not answer. It has to be on, with Lumus open, and in the same Wi-Fi unless you turned on Also away from home there.";
/** Tries again for a while. Time with the screen off does not count. */
async function patiently(l: Link, path: string, init: RequestInit, stop?: AbortSignal, patience = 45_000): Promise<any> {
  let spent = 0;
  for (let n = 0; ; n++) {
    const began = Date.now();
    try {
      return await once(l, path, init, stop);
    } catch (e) {
      if (stop?.aborted || e instanceof Refused) throw e;
      await pause(Math.min(4000, 400 * 2 ** n), stop);
      if (document.visibilityState === "visible") spent += Math.min(Date.now() - began, 45_000);
      if (spent > patience) throw new Refused(l.pc ? GONE : LOST);
    }
  }
}

export async function info(l: Link): Promise<Info> {
  if (l.pc) ways.delete(l.key);
  const v = l.pc ? await find(l).catch((e) => { throw e instanceof Refused ? e : new Refused(GONE); }) as any : await patiently(l, "/lumus/info", {}, undefined, 12_000);
  if (v.app !== "lumus-remote") throw new Refused("Something else answers at this address.");
  if (v.version !== 1) throw new Refused("The other side and this app do not fit together. Update both.");
  return { model: String(v.model).slice(0, 80), context: Number(v.context) || 8192, vision: !!v.vision, gpu: v.gpu ? String(v.gpu) : null,
    ...(l.pc && Array.isArray(v.models) ? { models: v.models.slice(0, 60).map((m: any) => ({ id: String(m.id), name: String(m.name).slice(0, 80), vision: !!m.vision })) } : {}) };
}

/** Ends the program over there, so a borrowed card does not go on counting its hours. */
export const halt = (l: Link) => once(l, "/lumus/stop", { method: "POST", body: "{}" });

/** Starting the same id twice is one job over there, so trying again is safe. */
export const start = (l: Link, id: string, body: object, stop?: AbortSignal) =>
  patiently(l, `/lumus/jobs/${id}`, { method: "POST", body: JSON.stringify({ path: "/v1/chat/completions", body: { ...body, stream: true } }) }, stop);
export const cancel = (l: Link, id: string) => void once(l, `/lumus/jobs/${id}`, { method: "DELETE" }).catch(() => {});

/** Follows an answer from its beginning, also one that was started before the app was closed. */
export async function follow(l: Link, id: string, on: (text: string, thinking: string) => void, stop?: AbortSignal): Promise<{ text: string; thinking: string; cut: boolean }> {
  let at = 0, rest = "", raw = "", thinking = "", cut = false;
  for (;;) {
    const p: Piece = await patiently(l, `/lumus/jobs/${id}?at=${at}&wait=20`, {}, stop);
    at = p.at;
    rest += p.text;
    if (p.status !== null && p.status >= 400) {
      if (!p.done) continue;
      let why = "";
      try { why = JSON.parse(rest).error.message; } catch { /* not in the usual form */ }
      throw new Refused(why ? `The model could not answer: ${why}` : "The model could not answer.");
    }
    const lines = rest.split("\n");
    rest = p.done ? "" : lines.pop()!;
    for (const line of lines) {
      if (!line.startsWith("data:")) continue;
      const d = line.slice(5).trim();
      if (!d || d === "[DONE]") continue;
      const v = JSON.parse(d);
      if (v.error) throw new Refused(`The model could not answer: ${v.error.message ?? "unknown reason"}`);
      const c = v.choices?.[0];
      raw += c?.delta?.content ?? "";
      thinking += c?.delta?.reasoning_content ?? "";
      if (c?.finish_reason === "length") cut = true;
    }
    const now = split(raw, thinking);
    on(now.text, now.thinking);
    if (p.done) return { ...now, cut };
  }
}

/** Some models write their thinking into the answer. */
export function split(raw: string, thinking: string) {
  const s = raw.trimStart();
  if (!s.startsWith("<think>")) return "<think>".startsWith(s) && s ? { text: "", thinking } : { text: s, thinking };
  const [a, ...b] = s.slice(7).split("</think>");
  return { text: b.join("</think>").trimStart(), thinking: (thinking + a).trim() };
}

export interface Said { role: "user" | "assistant"; text: string; thinking?: string; image?: string; /** The file of a picture that was drawn on the phone. Its text is then what was asked for. */ made?: string }
export const drawn = (m: Said) => (m.made ? `(You drew this picture: ${m.text})` : m.text);
const SYSTEM = "You are Lumus, a helpful assistant in a phone app. Answer clearly and to the point, in the language of the user. Use Markdown where it helps.";

/** The newest messages that fit in what the model can read, leaving a quarter for the answer. */
export function messages(all: Said[], i: Info, rules = "", as: Profile = LUMUS) {
  let room = i.context * 0.75 - 200;
  const out: object[] = [];
  for (let n = all.length - 1; n >= 0; n--) {
    const m = all[n];
    const picture = m.image && i.vision ? m.image : undefined;
    room -= drawn(m).length / 3 + (picture ? 1200 : 0) + 8;
    if (room < 0 && out.length) break;
    if (!m.text && !picture) continue;
    out.unshift({ role: m.role, content: picture ? [{ type: "text", text: m.text || "What is in this picture?" }, { type: "image_url", image_url: { url: picture } }] : drawn(m) });
  }
  // Chat templates expect the user to speak first.
  while (out.length > 1 && (out[0] as Said).role !== "user") out.shift();
  return [{ role: "system", content: system(SYSTEM, as, rules) }, ...out];
}
