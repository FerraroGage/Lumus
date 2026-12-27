import { MODELS, ramOf, specs, type File, type Model } from "./local";

/** Chat models on Hugging Face in the one kind of file that runs on a phone, .litertlm. */

const HOST = "https://huggingface.co";
/** With words to search for instead, when there may be another version for phones. */
export class Refused extends Error {
  constructor(why: string, readonly instead = "") { super(why); }
}
/** A repository in the search. */
export interface Hit { repo: string; name: string; maker: string; size: number | null; sees: boolean; loads: number; free: boolean }

interface Raw { id: string; downloads?: number; gated?: boolean | string; pipeline_tag?: string; siblings?: { rfilename: string }[] }
interface Repo extends Raw { sha: string; cardData?: { license?: string | string[]; license_name?: string }; siblings: { rfilename: string; size?: number; lfs?: { sha256: string } }[] }

async function ask<T>(path: string, stop?: AbortSignal): Promise<T> {
  let r: Response;
  try {
    r = await fetch(`${HOST}/api/models${path}`, { signal: stop, credentials: "omit", referrerPolicy: "no-referrer" });
  } catch (e) {
    if (stop?.aborted) throw e;
    throw new Refused("Hugging Face cannot be reached. Check the connection and try again.");
  }
  if (r.status === 401 || r.status === 403 || r.status === 404) throw new Refused("Hugging Face has no such model, or it is private.");
  if (r.status === 429) throw new Refused("Hugging Face asks to slow down. Try again in a few minutes.");
  if (!r.ok) throw new Refused(`Hugging Face answered with error ${r.status}.`);
  return r.json();
}

/** What a link, or the owner and name of a repository, points to. Null when it is just words. */
export function pointed(text: string): { repo: string; path?: string } | null {
  const t = text.trim();
  const link = t.match(/(?:^|\s|\/\/|www\.)(?:huggingface\.co|hf\.co)\/([\w.-]+\/[\w.-]+)(?:\/(?:blob|resolve)\/[^/\s]+\/([^\s?#]+))?/i);
  if (link) return /^(?:datasets|spaces|collections|models|docs|papers|blog|api)\//i.test(link[1]) ? null : { repo: link[1], path: link[2] && decodeURIComponent(link[2]) };
  return /^[\w.-]+\/[\w.-]+$/.test(t) ? { repo: t } : null;
}

const OTHER = /embed|tts|speech|whisper|asr\b|parakeet|moonshine|kokoro|phonon|flux|diffusion|guard|shield|proofread|summariz|ocr|rerank|translat|hy-mt|bench|-base\b|tiny-random/i;
const CHAT = [undefined, "text-generation", "image-text-to-text", "any-to-any"];
/** For other chips and computers, or for an older engine. */
const FOREIGN = /mac_gpu|coreai|qualcomm|mediatek|intel|samsung|(?:^|[_.-])(?:mt\d{4}|(?:sm|qcs|sxr)\d{4}|web|npu|v0190)(?=[_.-])|npu_uncompiled|past_releases|experimental\//i;
const PIXEL = /(?:tensor_|[_-])(g\d)(?=[_.-])/i;
const mine = () => specs?.chip.match(/Tensor (G\d)/i)?.[1].toLowerCase();
/** Whether a file is made for the AI chip of this phone, for any phone, or not for this one. */
export function made(path: string): "ai" | "any" | "no" {
  if (!path.endsWith(".litertlm") || FOREIGN.test(path)) return "no";
  const pixel = path.match(PIXEL)?.[1].toLowerCase();
  return !pixel ? "any" : pixel === mine() ? "ai" : "no";
}

/** Billions of parameters, going by the name. */
export function billions(name: string): number | null {
  const m = [...name.matchAll(/(?:^|[-_ .]|(?<=-)e)(\d+(?:\.\d+)?)(b|m)(?=$|[-_ .])/gi)][0];
  return m ? (m[2].toLowerCase() === "m" ? +m[1] / 1000 : +m[1]) : null;
}
const sees = (name: string, tag?: string) => /(?:^|[-_])(?:vl|vlm|vision)(?=$|[-_.])|gemma-?(?:3n|4)|smolvlm|minicpm-v/i.test(name) || tag === "image-text-to-text";
const tidy = (name: string) => name.replace(/[-_]?litert(?:[-_]?lm)?$/i, "").replace(/[-_]/g, " ").trim();

/** Changed so that it refuses less, going by the name. */
export const uncensored = (name: string) => /uncensored|abliterated|heretic/i.test(name);

/** Small enough to answer quickly on a good phone. */
export const QUICK = 2;
export async function search(words: string, free: boolean, stop: AbortSignal): Promise<Hit[]> {
  const query = (w: string) => `sort=downloads&direction=-1&limit=200&expand[]=siblings&expand[]=gated&expand[]=downloads&expand[]=pipeline_tag${w.trim() ? `&search=${encodeURIComponent(w.trim())}` : ""}`;
  // Not all of the models from Google's own community carry the tag.
  const asks = free ? ["uncensored", "abliterated", "heretic"].map((k) => `?filter=litert-lm&${query(`${words} ${k}`)}`) : ["author=litert-community", "filter=litert-lm"].map((k) => `?${k}&${query(words)}`);
  const all = (await Promise.all(asks.map((a) => ask<Raw[]>(a, stop)))).flat();
  const most = specs ? ramOf(specs) : 8;
  return all
    .filter((r, i) => all.findIndex((x) => x.id === r.id) === i && !r.gated && uncensored(r.id) === free && CHAT.includes(r.pipeline_tag ?? undefined) && !OTHER.test(r.id.split("/")[1]) && r.siblings?.some((s) => made(s.rfilename) !== "no"))
    .map((r) => ({ repo: r.id, name: tidy(r.id.split("/")[1]), maker: r.id.split("/")[0], size: billions(r.id.split("/")[1]), sees: sees(r.id, r.pipeline_tag), loads: r.downloads ?? 0, free }))
    // At four bits, a billion parameters take about 0.6 GB.
    .filter((h) => h.size === null || h.size * 0.6 * 1.6 + 2 <= most)
    .sort((a, b) => b.loads - a.loads);
}

/** The files of a repository that this phone can use, the best one first. */
export async function open(repo: string, path?: string): Promise<Model[]> {
  const r = await ask<Repo>(`/${repo}?blobs=true`);
  if (r.gated) throw new Refused("The makers of this model want you to accept their terms on Hugging Face first. Lumus cannot do that, so it cannot get this one.");
  const all = r.siblings.filter((s) => s.rfilename.endsWith(".litertlm"));
  if (!all.length) throw new Refused("This model has no .litertlm file, the only kind that runs on a phone.", r.id.split("/")[1].replace(/[-_](?:gguf|onnx|awq|gptq|mlx|\d+bit).*$/i, ""));
  if (path && !all.some((s) => s.rfilename === path)) throw new Refused("The link does not lead to a .litertlm file, the only kind that runs on a phone.");
  const fits = all.filter((s) => (path ? s.rfilename === path : true) && made(s.rfilename) !== "no" && s.size && s.lfs);
  if (!fits.length) throw new Refused("The files of this model are made for other chips.");
  const rank = (p: string) => (made(p) === "ai" ? 0 : /gpu/i.test(p) ? 1 : 2);
  const [maker, name] = r.id.split("/");
  const terms = r.cardData?.license === "other" ? r.cardData.license_name : r.cardData?.license;
  return fits
    .sort((a, b) => rank(a.rfilename) - rank(b.rfilename) || a.size! - b.size!)
    .map((s) => {
      const known = MODELS.find((m) => m.files[0].sha === s.lfs!.sha256);
      if (known) return known;
      const base = s.rfilename.split("/").at(-1)!, g = s.size! / 1e9, ai = made(s.rfilename) === "ai";
      const file: File = { name: `${maker}--${name}--${base}`.replace(/[^\w.-]/g, "-").replace(/^[^A-Za-z0-9]+/, "").slice(-180).replace(/^[^A-Za-z0-9]+/, ""), repo: r.id, at: r.sha, path: s.rfilename, size: s.size!, sha: s.lfs!.sha256 };
      const context = +(base.match(/(?:ekv|ctx)(\d{3,})/i)?.[1] ?? 4096);
      return {
        id: `hub:${r.id}/${s.rfilename}`, name: tidy(name), maker, job: "chat", own: true, license: [terms].flat()[0] ?? "licence not stated",
        text: `${base}${ai ? ". Made for the AI chip of this phone." : ""}`, files: [file], graphics: !ai, ai,
        well: Math.round(g * 2 + 3), least: Math.floor(g * 1.6 + 2), room: Math.min(4096, context),
        sees: !ai && sees(`${name} ${base}`.replace(/ /g, "-"), r.pipeline_tag), thinks: /qwen3|gemma-4|smollm3|think|lfm3/i.test(name),
      } satisfies Model;
    });
}
export const about = (h: Hit) => [h.maker === "litert-community" ? "" : h.maker, h.size ? (h.size < 1 ? `${Math.round(h.size * 1000)} million parameters` : `${h.size} billion parameters`) : "", h.sees ? "sees pictures" : "", h.loads >= 1e6 ? `${(h.loads / 1e6).toFixed(1)}M downloads` : h.loads >= 1000 ? `${Math.round(h.loads / 1000)}k downloads` : `${h.loads} downloads`].filter(Boolean).join(", ");
