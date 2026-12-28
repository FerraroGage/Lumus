/** How the phone finds a PC again that has moved. */

/** A place in the network at home. The Android side checks this again. */
export const home = (p: unknown): p is string => typeof p === "string" && /^(?:(?:\d{1,3}\.){3}\d{1,3}|[a-z0-9-]{1,63}\.local):\d{2,5}$/.test(p);
/** Only the kind of tunnel that Lumus opens. */
export const tunnel = (u: unknown) => (typeof u === "string" && /^https:\/\/[a-z0-9-]+\.trycloudflare\.com$/.test(u) ? u : "");

const NOTES = "https://ntfy.sh";
const bytes = (t: string) => new TextEncoder().encode(t);
/** Reads the note, see leave_note in phones.rs. Its place and its lock both come from the key. */
export async function noted(key: string): Promise<{ url: string; lan: string[] } | null> {
  const late = new AbortController();
  const t = setTimeout(() => late.abort(), 10_000);
  try {
    const hash = (what: string) => crypto.subtle.digest("SHA-256", bytes(`${key} ${what}`));
    const place = [...new Uint8Array(await hash("place"))].map((b) => b.toString(16).padStart(2, "0")).join("").slice(0, 40);
    const r = await fetch(`${NOTES}/lumus${place}/json?poll=1&since=12h`, { cache: "no-store", credentials: "omit", referrerPolicy: "no-referrer", signal: late.signal });
    const lines = (await r.text()).trim().split("\n").filter(Boolean).map((x) => JSON.parse(x)).filter((e) => e.event === "message");
    const k = await crypto.subtle.importKey("raw", await hash("lock"), "AES-GCM", false, ["decrypt"]);
    // Anyone could write there, but only the PC can lock a note so that it opens.
    for (const e of lines.reverse()) {
      try {
        const b = Uint8Array.from(atob(String(e.message)), (c) => c.charCodeAt(0));
        const v = JSON.parse(new TextDecoder().decode(await crypto.subtle.decrypt({ name: "AES-GCM", iv: b.slice(0, 12) }, k, b.slice(12))));
        return { url: tunnel(v.url), lan: Array.isArray(v.lan) ? v.lan.filter(home) : [] };
      } catch { /* not from the PC */ }
    }
  } catch { /* no internet, or no note */ } finally { clearTimeout(t); }
  return null;
}
