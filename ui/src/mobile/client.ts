import { LUMUS, system, type Profile } from "./profiles";
/** Talks to remote/lumus_remote.py. An answer is collected in pieces, because the tunnel in
 *  between does not pass on streams and a phone drops its connection when the screen goes off. */

export interface Info { model: string; context: number; vision: boolean; gpu: string | null }
export interface Link { url: string; key: string }
export interface Piece { status: number | null; type: string | null; text: string; at: number; done: boolean }
export class Refused extends Error {}

const BAD = "This is not a Lumus link. Copy the whole line that starts with lumus://";
export function parseLink(text: string): Link {
  const m = text.match(/lumus:\/\/connect\?(\S+)/);
  const q = new URLSearchParams(m?.[1] ?? "");
  const key = q.get("key") ?? "";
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

async function once(l: Link, path: string, init: RequestInit, stop?: AbortSignal): Promise<any> {
  const c = new AbortController();
  const end = () => c.abort();
  const t = setTimeout(end, 40_000);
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
      if (spent > patience) throw new Refused(LOST);
    }
  }
}

export async function info(l: Link): Promise<Info> {
  const v = await patiently(l, "/lumus/info", {}, undefined, 12_000);
  if (v.app !== "lumus-remote") throw new Refused("Something else answers at this address.");
  if (v.version !== 1) throw new Refused("The notebook and this app do not fit together. Update both.");
  return { model: String(v.model).slice(0, 80), context: Number(v.context) || 8192, vision: !!v.vision, gpu: v.gpu ? String(v.gpu) : null };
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
