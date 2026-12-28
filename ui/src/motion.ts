import { useLayoutEffect, useRef } from "preact/hooks";

const less = matchMedia("(prefers-reduced-motion: reduce)");
export const EASE = "cubic-bezier(.2, .8, .2, 1)";
/** Nothing at all should move. */
export const still = () => less.matches || document.documentElement.dataset.motion === "off";
/** Things may swing and travel, and not only fade. */
export const lively = () => !still() && document.documentElement.dataset.motion !== "calm";

/**
 * Tells a row of buttons where its chosen one is, so a single highlight can slide
 * there (style.css draws it from these numbers).
 */
export function useSlide<T extends HTMLElement>(chosen: unknown) {
  const box = useRef<T>(null);
  const place = () => {
    const b = box.current;
    if (!b) return;
    const on = b.querySelector<HTMLElement>(":scope > .on");
    b.dataset.slide = on ? "on" : "off";
    if (!on) return;
    for (const [k, v] of [["x", on.offsetLeft], ["y", on.offsetTop], ["w", on.offsetWidth], ["h", on.offsetHeight]]) b.style.setProperty(`--${k}`, `${v}px`);
  };
  useLayoutEffect(place, [chosen]);
  useLayoutEffect(() => {
    const o = new ResizeObserver(place);
    o.observe(box.current!);
    return () => o.disconnect();
  }, []);
  return box;
}

/** Lets something that has just jumped to a new height glide there from where it was. */
export function glide(el: Element | null | undefined, from: number | undefined) {
  if (!el || from === undefined || still()) return;
  const by = from - el.getBoundingClientRect().top;
  if (Math.abs(by) > 2) el.animate([{ transform: `translateY(${by}px)` }, { transform: "none" }], { duration: 420, easing: EASE });
}

/** Runs the way out of something before it is taken off the page. */
export const leave = (ms: number, then: () => void) => void (still() ? then() : setTimeout(then, ms));

/** Changes the page while the new look spreads from a point, like light from a lamp. */
export function spread(x: number, y: number, change: () => void) {
  const d = document as Document & { startViewTransition?: (f: () => void) => { ready: Promise<void> } };
  // Other engines than the one in Windows have it too, but not all of them survive it.
  if (!d.startViewTransition || !navigator.userAgent.includes("Chrome/") || !lively()) return change();
  const far = Math.hypot(Math.max(x, innerWidth - x), Math.max(y, innerHeight - y));
  const root = document.documentElement;
  root.classList.add("spreading");
  const t = d.startViewTransition(change);
  void t.ready.then(() => {
    const a = root.animate({ clipPath: [`circle(0 at ${x}px ${y}px)`, `circle(${far}px at ${x}px ${y}px)`] }, { duration: 620, easing: "cubic-bezier(.35, 0, .25, 1)", pseudoElement: "::view-transition-new(root)" });
    a.onfinish = () => root.classList.remove("spreading");
  }, () => root.classList.remove("spreading"));
}
