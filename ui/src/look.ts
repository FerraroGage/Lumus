import { getCurrentWebview } from "@tauri-apps/api/webview";
import { signal } from "@preact/signals";
import { settings } from "./state";
import type { Look, Settings } from "./types";

/** The colors to choose from. style.css has the numbers behind each name. */
export const COLORS: { id: string; name: string }[] = [
  { id: "clay", name: "Clay" },
  { id: "moss", name: "Moss" },
  { id: "harbor", name: "Harbor" },
  { id: "plum", name: "Plum" },
  { id: "rose", name: "Rose" },
  { id: "honey", name: "Honey" },
  { id: "slate", name: "Slate" },
  { id: "midnight", name: "Midnight" },
];

const system = matchMedia("(prefers-color-scheme: dark)");
const less = matchMedia("(prefers-reduced-motion: reduce)");
export const dark = signal(system.matches);

/** Black or white, whichever can be read on this color. */
export function readable(hex: string): string {
  const [r, g, b] = [1, 3, 5].map((i) => { const c = parseInt(hex.slice(i, i + 2), 16) / 255; return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4; });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b > 0.24 ? "#17120d" : "#ffffff";
}

const LOOK = "lumus.look";
type Kept = Pick<Settings, "theme" | "look">;
/** What was chosen last, for the moment before the settings are there. */
function before(): Kept | null {
  try { return JSON.parse(localStorage.getItem(LOOK) ?? "null") as Kept | null; } catch { return null; }
}

let zoomed = 100;
export function paint() {
  const s: Kept | null = settings.value ?? before();
  const root = document.documentElement;
  const theme = s?.theme ?? "system";
  const look: Partial<Look> = s?.look ?? {};
  dark.value = theme === "system" ? system.matches : theme === "dark";
  root.dataset.theme = dark.value ? "dark" : "light";
  root.dataset.color = COLORS.some((c) => c.id === look.color) ? look.color : "clay";
  root.dataset.letters = look.letters ?? "serif";
  root.dataset.motion = less.matches ? "off" : look.motion ?? "full";
  const size = look.size ?? 100;
  if (size !== zoomed && settings.value) {
    zoomed = size;
    void getCurrentWebview().setZoom(size / 100).catch(() => {});
  }
  const own = /^#[0-9a-f]{6}$/i.test(look.accent ?? "") ? look.accent! : null;
  root.dataset.own = own ? "yes" : "";
  root.style.setProperty("--own", own ?? "");
  root.style.setProperty("--on-own", own ? readable(own) : "");
  if (settings.value) localStorage.setItem(LOOK, JSON.stringify({ theme: settings.value.theme, look: settings.value.look }));
}
system.addEventListener("change", paint);
less.addEventListener("change", paint);
