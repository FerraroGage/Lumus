import { useEffect, useRef } from "preact/hooks";
import { lively, still, spread } from "./motion";
import { dark, paint } from "./look";
import { nudge, push, saveSettings } from "./state";

/** Two things that hang on each other: the cord on the ceiling, and the lamp on the cord. */
interface Swing { cord: number; cordBy: number; lamp: number; lampBy: number }

/** Switches between light and dark, with the new look spreading from here. */
export function flip(x: number, y: number) {
  const theme = dark.value ? "light" : "dark";
  // The page is painted inside the change, so both looks are whole pictures.
  spread(x, y, () => {
    void saveSettings({ theme });
    paint();
  });
  nudge(1.6);
}

/**
 * The lamp of Lumus on its cord. It is on while a model is loaded, breathes while one works,
 * swings when something happens and turns the light of the whole app on and off by its chain.
 */
export function Lamp({ cord, size, on, works, beam, chain = true }: { cord: number; size: number; on: boolean; works: boolean; beam?: boolean; chain?: boolean }) {
  const box = useRef<SVGSVGElement>(null);
  const line = useRef<SVGPathElement>(null);
  const head = useRef<SVGGElement>(null);
  const pull = useRef<SVGGElement>(null);
  const s = useRef<Swing>({ cord: 0, cordBy: 0, lamp: 0, lampBy: 0 });
  const down = useRef(0);
  const frame = useRef(0);
  const k = size / 100;
  // Room for the swing and the light around it.
  const [w, h] = [size * (beam ? 5 : 1.9), cord + size * (beam ? 1.15 : 1.32)];

  const draw = () => {
    const { cord: a, lamp: b } = s.current;
    const [x, y] = [Math.sin(a) * cord, Math.cos(a) * cord];
    // The cord bows a little when the lamp trails behind it.
    const bow = (b - a) * cord * 0.32;
    line.current?.setAttribute("d", `M0 0Q${x / 2 + bow} ${y / 2} ${x} ${y}`);
    head.current?.setAttribute("transform", `translate(${x} ${y}) rotate(${(-b * 180) / Math.PI}) scale(${k})`);
    pull.current?.setAttribute("transform", `translate(0 ${down.current / k})`);
  };
  const run = () => {
    if (frame.current || still()) return;
    let last = performance.now();
    const step = (now: number) => {
      const dt = Math.min(0.032, (now - last) / 1000);
      last = now;
      const v = s.current;
      const g = 900 / Math.max(60, cord);
      v.cordBy += (-g * 2.6 * Math.sin(v.cord) - v.cordBy * 0.9) * dt;
      v.lampBy += ((v.cord - v.lamp) * 90 - v.lampBy * 5) * dt;
      v.cord += v.cordBy * dt;
      v.lamp += v.lampBy * dt;
      draw();
      const quiet = Math.abs(v.cord) + Math.abs(v.lamp) < 0.0012 && Math.abs(v.cordBy) + Math.abs(v.lampBy) < 0.004;
      if (quiet) {
        s.current = { cord: 0, cordBy: 0, lamp: 0, lampBy: 0 };
        draw();
        frame.current = 0;
      } else frame.current = requestAnimationFrame(step);
    };
    frame.current = requestAnimationFrame(step);
  };
  const swing = (by: number) => {
    if (!lively()) return;
    s.current.cordBy = Math.max(-1.1, Math.min(1.1, s.current.cordBy + by));
    run();
  };

  useEffect(() => {
    draw();
    // Hung up a moment ago, so it still moves a little.
    if (lively()) {
      s.current.cord = beam ? 0.1 : 0.16;
      run();
    }
    return () => { cancelAnimationFrame(frame.current); frame.current = 0; };
  }, []);
  useEffect(draw, [cord, size]);
  useEffect(() => {
    let seen = push.value.n;
    return push.subscribe((p) => {
      if (p.n === seen) return;
      seen = p.n;
      swing(p.by * 0.34);
    });
  }, []);
  // A hand that passes by moves it.
  useEffect(() => {
    let lastX = 0, at = 0;
    const move = (e: PointerEvent) => {
      const speed = e.timeStamp - at < 80 ? (e.clientX - lastX) / Math.max(4, e.timeStamp - at) : 0;
      lastX = e.clientX;
      at = e.timeStamp;
      if (Math.abs(speed) < 0.35 || down.current || !box.current) return;
      const r = box.current.getBoundingClientRect();
      const [x, y] = [r.left + r.width / 2 + Math.sin(s.current.cord) * cord, r.top + cord + size * 0.35];
      if (Math.abs(e.clientX - x) < size * 0.55 && Math.abs(e.clientY - y) < size * 0.6) swing(Math.max(-0.16, Math.min(0.16, speed * 0.06)));
    };
    addEventListener("pointermove", move, { passive: true });
    return () => removeEventListener("pointermove", move);
  }, [cord, size]);

  const LONG = 13;
  const grab = (e: PointerEvent) => {
    const from = e.clientY;
    const el = e.currentTarget as Element;
    el.setPointerCapture(e.pointerId);
    e.preventDefault();
    const move = (m: PointerEvent) => { down.current = Math.max(0, Math.min(LONG, m.clientY - from)); draw(); };
    const up = () => {
      el.removeEventListener("pointermove", move as EventListener);
      el.removeEventListener("pointerup", up);
      el.removeEventListener("pointercancel", up);
      switchIt();
    };
    down.current = 3;
    draw();
    el.addEventListener("pointermove", move as EventListener);
    el.addEventListener("pointerup", up);
    el.addEventListener("pointercancel", up);
  };
  const switchIt = () => {
    const r = pull.current!.getBoundingClientRect();
    flip(r.left + r.width / 2, r.bottom - 6);
    // The chain springs back.
    const from = Math.max(down.current, 8), t0 = performance.now();
    const back = (now: number) => {
      const t = Math.min(1, (now - t0) / 320);
      down.current = still() ? 0 : from * (1 - t) ** 2 * Math.cos(t * 9);
      draw();
      if (t < 1) requestAnimationFrame(back);
      else { down.current = 0; draw(); }
    };
    requestAnimationFrame(back);
  };

  return (
    <svg ref={box} class={`hanging${on ? " on" : ""}${works ? " works" : ""}`} width={w} height={h} viewBox={`${-w / 2} 0 ${w} ${h}`} overflow="visible" role={chain ? undefined : "img"} aria-hidden={chain ? undefined : "true"}>
      <path ref={line} fill="none" stroke="currentColor" stroke-width={Math.max(1.6, size * 0.035)} stroke-linecap="round" />
      <g ref={head}>
        {beam && <path class="beam" d="M-46 34L-190 330H190L46 34z" />}
        <path class="halo" d="M-62 40a62 62 0 0 0 124 0z" />
        <path d="M-6-4h12v14h-12z" fill="currentColor" />
        <path d="M-46 34a46 46 0 0 1 92 0z" fill="currentColor" />
        <path d="M-52 35.500h104" stroke="currentColor" stroke-width="8" stroke-linecap="round" />
        <path class="bulb" d="M-20 44a20 20 0 0 0 40 0z" />
        {chain && (
          <g ref={pull} class="chain" role="button" tabIndex={0} aria-label="Pull the chain to switch between light and dark" onPointerDown={grab} onKeyDown={(e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); switchIt(); } }}>
            <title>Pull for light or dark</title>
            <path d="M34 40v34" stroke="currentColor" stroke-width="2.6" stroke-dasharray="1 4.6" stroke-linecap="round" />
            <circle cx="34" cy="79" r="5.500" fill="currentColor" />
            <path class="grip" d="M18 38h32v52h-32z" />
          </g>
        )}
      </g>
    </svg>
  );
}
