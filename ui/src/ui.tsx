import type { ComponentChildren, JSX } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { signal } from "@preact/signals";
import { createPortal } from "preact/compat";
import { Icon, type IconName } from "./icons";
import { leave, useSlide } from "./motion";
import { toast } from "./state";

type BtnProps = Omit<JSX.IntrinsicElements["button"], "icon" | "size"> & { kind?: "primary" | "plain" | "quiet" | "danger"; icon?: IconName; small?: boolean };
export const Button = ({ kind = "plain", icon, small, children, class: c, ...rest }: BtnProps) => (
  <button type="button" class={`btn ${kind}${small ? " small" : ""}${c ? ` ${c}` : ""}`} {...rest}>
    {icon && <Icon name={icon} size={small ? 15 : 17} />}
    {children}
  </button>
);
export const IconButton = ({ icon, label, size = 17, ...rest }: Omit<JSX.IntrinsicElements["button"], "icon" | "size"> & { icon: IconName; label: string; size?: number }) => (
  <button type="button" class="icon-btn" aria-label={label} title={label} {...rest}>
    <Icon name={icon} size={size} />
  </button>
);

export const Meter = ({ value, label }: { value: number; label: string }) => (
  <div class="meter" role="progressbar" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(value * 100)}>
    <div style={{ transform: `scaleX(${Math.min(1, Math.max(0, value || 0))})` }} />
  </div>
);

export function Choice<T extends string>({ value, options, onChange, label }: { value: T; options: { value: T; label: string }[]; onChange: (v: T) => void; label: string }) {
  const box = useSlide<HTMLDivElement>(value);
  return (
    <div ref={box} class="choice slide" role="radiogroup" aria-label={label}>
      {options.map((o, i) => (
        <button
          type="button" role="radio" aria-checked={o.value === value} tabIndex={o.value === value ? 0 : -1} class={o.value === value ? "on" : ""}
          onClick={() => onChange(o.value)}
          onKeyDown={(e) => {
            const d = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
            if (!d) return;
            e.preventDefault();
            const n = (i + d + options.length) % options.length;
            onChange(options[n].value);
            (e.currentTarget.parentElement!.children[n] as HTMLElement).focus();
          }}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

export const Switch = ({ on, onChange, label, disabled }: { on: boolean; onChange: (v: boolean) => void; label: string; disabled?: boolean }) => (
  <button type="button" role="switch" disabled={disabled} aria-checked={on} aria-label={label} class={`switch${on ? " on" : ""}`} onClick={() => onChange(!on)}>
    <span />
  </button>
);

export function Dialog({ title, onClose, children, wide }: { title: string; onClose: () => void; children: ComponentChildren; wide?: boolean }) {
  const ref = useRef<HTMLDialogElement>(null);
  const [out, setOut] = useState(false);
  useEffect(() => ref.current?.showModal(), []);
  const shut = () => {
    if (out) return;
    setOut(true);
    leave(130, () => ref.current?.close());
  };
  return (
    <dialog ref={ref} class={`${wide ? "wide" : ""}${out ? " out" : ""}`} aria-label={title} onClose={onClose} onCancel={(e) => { e.preventDefault(); shut(); }} onMouseDown={(e) => e.target === ref.current && shut()}>
      <div class="dialog-in">
        <header>
          <h2>{title}</h2>
          <IconButton icon="x" label="Close" onClick={shut} />
        </header>
        {children}
      </div>
    </dialog>
  );
}

const asking = signal<{ title: string; text: string; ok: string; run: () => void } | null>(null);
export const confirm = (title: string, text: string, ok: string, run: () => void) => (asking.value = { title, text, ok, run });
export function Confirm() {
  const a = asking.value;
  if (!a) return null;
  return (
    <Dialog title={a.title} onClose={() => (asking.value = null)}>
      <p>{a.text}</p>
      <footer>
        <Button onClick={() => (asking.value = null)}>Cancel</Button>
        <Button kind="danger" autofocus onClick={() => { asking.value = null; a.run(); }}>{a.ok}</Button>
      </footer>
    </Dialog>
  );
}

export async function copy(text: string, what = "Copied.") {
  try {
    await navigator.clipboard.writeText(text);
    toast(what);
  } catch {
    toast("Could not copy.", true);
  }
}

/** Saves when the field loses focus or Enter is pressed, not on every key. */
export function Field({ value, onSave, label, type = "text", area, ...rest }: { value: string; onSave: (v: string) => void; label: string; type?: "text" | "number" | "password"; area?: boolean; rows?: number; placeholder?: string; min?: number; max?: number }) {
  const [v, set] = useState(value);
  useEffect(() => set(value), [value]);
  const save = () => v !== value && onSave(v);
  if (area) return <textarea aria-label={label} rows={4} value={v} onInput={(e) => set(e.currentTarget.value)} onBlur={save} {...rest} />;
  return <input aria-label={label} {...({ type } as object)} value={v} onInput={(e) => set(e.currentTarget.value)} onBlur={save} onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()} {...rest} />;
}

export interface Item { icon?: IconName; label: string; note?: string; bad?: boolean; run: () => void }
/** A button that opens a short list. */
export function Menu({ icon, label, items, size = 15, children, up }: { icon: IconName; label: string; items: () => (Item | null)[]; size?: number; children?: ComponentChildren; up?: boolean }) {
  const [at, setAt] = useState<{ x: number; y: number; below: boolean } | null>(null);
  const btn = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const shut = (back = false) => { setAt(null); if (back) btn.current?.focus(); };
  useEffect(() => {
    if (!at) return;
    list.current?.querySelector("button")?.focus({ preventScroll: true });
    const out = (e: Event) => { if (!list.current?.contains(e.target as Node) && !btn.current?.contains(e.target as Node)) shut(); };
    const gone = () => shut();
    addEventListener("pointerdown", out, true);
    addEventListener("resize", gone);
    addEventListener("wheel", out, { capture: true, passive: true });
    return () => { removeEventListener("pointerdown", out, true); removeEventListener("resize", gone); removeEventListener("wheel", out, true); };
  }, [at]);
  const toggle = () => {
    if (at) return shut();
    const r = btn.current!.getBoundingClientRect();
    const below = !up && r.bottom < innerHeight * 0.6;
    setAt({ x: Math.min(r.left, innerWidth - 256), y: below ? r.bottom + 4 : innerHeight - r.top + 4, below });
  };
  const step = (e: KeyboardEvent) => {
    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); return shut(true); }
    const d = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
    if (!d) return;
    e.preventDefault();
    const all = [...list.current!.querySelectorAll("button")];
    all[(all.indexOf(document.activeElement as HTMLButtonElement) + d + all.length) % all.length]?.focus();
  };
  return (
    <>
      <button ref={btn} type="button" class={children ? "menu-btn" : "icon-btn"} aria-label={label} title={label} aria-haspopup="menu" aria-expanded={!!at} onClick={(e) => { e.stopPropagation(); toggle(); }}><Icon name={icon} size={size} />{children}</button>
      {at && createPortal(
        <div ref={list} class={`menu ${at.below ? "below" : "above"}`} role="menu" aria-label={label} style={{ left: `${at.x}px`, [at.below ? "top" : "bottom"]: `${at.y}px` }} onKeyDown={step}>
          {items().map((i) => i && <button type="button" role="menuitem" class={i.bad ? "bad" : ""} onClick={() => { shut(); i.run(); }}>{i.icon && <Icon name={i.icon} size={16} />}<span>{i.label}{i.note && <small>{i.note}</small>}</span></button>)}
        </div>, document.getElementById("app")!)}
    </>
  );
}
