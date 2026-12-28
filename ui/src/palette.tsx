import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import { signal } from "@preact/signals";
import { act, call, chats, current, installed, newChat, openChat, overview, page, refresh, saveSettings, type Page } from "./state";
import { Icon, type IconName } from "./icons";
import { flip } from "./lamp";
import { goTo, SECTIONS } from "./sections";
import type { Found } from "./types";

/** Whether the box for finding and doing things is open. */
export const palette = signal(false);

interface Thing { icon: IconName; label: string; note?: string; run: () => void }

export function Palette() {
  const [q, setQ] = useState("");
  const [at, setAt] = useState(0);
  const [found, setFound] = useState<Found[]>([]);
  const box = useRef<HTMLDialogElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const ask = q.trim();
  useEffect(() => box.current?.showModal(), []);
  useEffect(() => {
    setAt(0);
    if (ask.length < 2) return setFound([]);
    let on = true;
    const t = setTimeout(() => void call<Found[]>("search_chats", { ask }).then((f) => on && setFound(f), () => {}), 120);
    return () => { on = false; clearTimeout(t); };
  }, [ask]);

  const go = (p: Page) => () => (page.value = p);
  const o = overview.value!;
  const all: Thing[] = useMemo(() => [
    { icon: "plus", label: "New chat", note: "Ctrl+N", run: () => newChat() },
    { icon: "library", label: "Library", run: go("library") },
    { icon: "models", label: "Models", run: go("models") },
    { icon: "connect", label: "Connectors", run: go("connect") },
    { icon: "settings", label: "Settings", note: "Ctrl+,", run: go("settings") },
    { icon: "bolt", label: "Switch between light and dark", run: () => flip(innerWidth / 2, 0) },
    ...(o.loaded ? [{ icon: "x" as const, label: "Free the graphics memory", note: o.loaded, run: () => void act("unload") }] : []),
    ...installed.value.filter((m) => m.roles.includes("chat") && m.id !== o.inUse.conductor).map((m) => ({ icon: "chat" as const, label: `Chat with ${m.name}`, run: () => void saveSettings({ conductor: m.id }).then(refresh) })),
    ...SECTIONS.map((s) => ({ icon: s.icon, label: `Settings: ${s.name}`, run: () => goTo(s.id) })),
  ], [o]);
  const words = ask.toLowerCase().split(/\s+/).filter(Boolean);
  const things: Thing[] = [
    ...all.filter((t) => words.length && words.every((w) => t.label.toLowerCase().includes(w))),
    ...(ask.length < 2 ? chats.value.filter((c) => c.id !== current.value?.id).slice(0, 6).map((c) => ({ icon: "chat" as const, label: c.title, run: () => void openChat(c.id) })) : found.slice(0, 12).map((f) => ({ icon: "chat" as const, label: f.title, note: f.text, run: () => void openChat(f.id) }))),
    ...(words.length ? [] : all.slice(0, 7)),
  ];
  const shut = () => { box.current?.close(); palette.value = false; };
  const pick = (t: Thing | undefined) => { if (t) { shut(); t.run(); } };
  const move = (d: number) => {
    const n = (at + d + things.length) % Math.max(1, things.length);
    setAt(n);
    (list.current?.children[n] as HTMLElement | undefined)?.scrollIntoView({ block: "nearest" });
  };
  return (
    <dialog ref={box} class="palette" aria-label="Search and do anything" onCancel={(e) => { e.preventDefault(); shut(); }} onMouseDown={(e) => e.target === box.current && shut()}>
      <label class="find big"><Icon name="search" size={18} />
        <input autofocus value={q} placeholder="Find a chat or do something" aria-controls="palette-list" onInput={(e) => setQ(e.currentTarget.value)}
          onKeyDown={(e) => {
            if (e.key === "ArrowDown" || e.key === "ArrowUp") { e.preventDefault(); move(e.key === "ArrowDown" ? 1 : -1); }
            else if (e.key === "Enter") { e.preventDefault(); pick(things[at]); }
          }} />
      </label>
      <ul id="palette-list" ref={list}>
        {things.map((t, i) => (
          <li key={`${t.label}${i}`}><button type="button" tabIndex={-1} class={i === at ? "on" : ""} onPointerMove={() => i !== at && setAt(i)} onClick={() => pick(t)}><Icon name={t.icon} size={17} /><span>{t.label}</span>{t.note && <small>{t.note}</small>}</button></li>
        ))}
        {!things.length && <li class="none">Nothing found.</li>}
      </ul>
    </dialog>
  );
}
