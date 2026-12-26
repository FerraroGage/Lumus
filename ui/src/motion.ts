import { useLayoutEffect, useRef } from "preact/hooks";

const still = matchMedia("(prefers-reduced-motion: reduce)");
export const EASE = "cubic-bezier(.2, .8, .2, 1)";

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
  if (!el || from === undefined || still.matches) return;
  const by = from - el.getBoundingClientRect().top;
  if (Math.abs(by) > 2) el.animate([{ transform: `translateY(${by}px)` }, { transform: "none" }], { duration: 420, easing: EASE });
}

/** Runs the way out of something before it is taken off the page. */
export const leave = (ms: number, then: () => void) => void (still.matches ? then() : setTimeout(then, ms));
