import { useEffect, useState } from "preact/hooks";
import { Mark } from "./icons";
import type { Doing } from "./types";

/** One small moving picture for each kind of work, so waiting for a model looks different from its thinking. */
const PICTURE = {
  // Sheets land on the pile.
  load: <><path class="a1" d="M12 14l8 4-8 4-8-4z" /><path class="a2" d="M12 8l8 4-8 4-8-4z" /><path class="a3" d="M12 2l8 4-8 4-8-4z" /></>,
  // A reading line moves down the page.
  read: <><path class="dim" d="M5 5h14M5 10h14M5 15h14M5 20h9" /><path class="a1" d="M5 5h14" /></>,
  // Lines appear as if typed.
  write: <><path class="a1" pathLength={1} d="M4 6h16" /><path class="a2" pathLength={1} d="M4 12h16" /><path class="a3" pathLength={1} d="M4 18h10" /></>,
  // One passes the work to the others.
  plan: <><path class="dim" d="M12 8v4M5 16v-4h14v4" /><circle class="a1" cx="12" cy="5" r="2.6" /><circle class="a2" cx="5" cy="19" r="2.6" /><circle class="a3" cx="19" cy="19" r="2.6" /></>,
  // The picture is drawn in its frame.
  draw: <><path class="dim" d="M3 4h18v16H3z" /><path class="a1" pathLength={1} d="M3 17l5-6 4 4 3-3 6 6" /><circle class="a2" cx="15.5" cy="8.5" r="1.6" /></>,
  // A reel turns.
  film: <g class="a1"><circle cx="12" cy="12" r="9" /><circle cx="12" cy="7.5" r="1.9" /><circle cx="8.1" cy="14.2" r="1.9" /><circle cx="15.9" cy="14.2" r="1.9" /></g>,
  speak: <><path class="a1" d="M4 8v8" /><path class="a2" d="M9 4v16" /><path class="a3" d="M14 7v10" /><path class="a2" d="M19 5v14" /></>,
  // A globe turns.
  browse: <><circle cx="12" cy="12" r="9" /><path d="M3 12h18" /><ellipse class="a1" cx="12" cy="12" rx="9" ry="9" /></>,
  // Plug and socket find each other.
  connect: <><path class="a1" d="M2 12h4M6 8h2a4 4 0 0 1 0 8H6z" /><path class="a2" d="M22 12h-4M18 7h-1a3 3 0 0 0-3 3v4a3 3 0 0 0 3 3h1z" /></>,
  run: <><path d="M4 7l5 5-5 5" /><path class="a1" d="M12 18h8" /></>,
  download: <><path d="M5 20h14" /><path class="a1" d="M12 4v11M7 11l5 5 5-5" /></>,
  wait: <><path class="a1" d="M6 12h.01" /><path class="a2" d="M12 12h.01" /><path class="a3" d="M18 12h.01" /></>,
};

export const Working = ({ doing, size = 20 }: { doing: Doing; size?: number }) =>
  doing === "think" ? <Mark size={size} lit /> : (
    <svg class={`doing do-${doing}`} width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">{PICTURE[doing]}</svg>
  );

/** Counts up once something takes longer than a moment, so a slow model is not mistaken for a stuck one. */
export function Seconds({ since }: { since: number }) {
  const [, tick] = useState(0);
  useEffect(() => {
    const t = setInterval(() => tick((n) => n + 1), 1000);
    return () => clearInterval(t);
  }, []);
  const s = Math.floor((Date.now() - since) / 1000);
  // Hidden from screen readers, which would read out every second.
  return s < 3 ? null : <span class="secs" aria-hidden="true">{s < 60 ? `${s} s` : `${Math.floor(s / 60)} min ${s % 60} s`}</span>;
}
