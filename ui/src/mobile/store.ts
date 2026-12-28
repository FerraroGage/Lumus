import type { Info, Link, Said } from "./client";

export interface Chat { id: string; title: string; updated: number; messages: Said[]; /** The profile it is with. Lumus when there is none. */ as?: string; /** An answer that is still being collected. */ job?: string; /** Who collects it: "far" for the borrowed graphics card, or a model on the phone. */ on?: string }
export interface Saved { link: Link; info: Info; /** The model of the PC that answers. Lumus there picks one when it is empty. */ model?: string }

const open = new Promise<IDBDatabase>((ok, no) => {
  const r = indexedDB.open("lumus", 1);
  r.onupgradeneeded = () => r.result.createObjectStore("chats", { keyPath: "id" });
  r.onsuccess = () => ok(r.result);
  r.onerror = () => no(r.error);
});
const run = async <T>(mode: IDBTransactionMode, f: (s: IDBObjectStore) => IDBRequest<T>) => {
  const s = (await open).transaction("chats", mode).objectStore("chats");
  return new Promise<T>((ok, no) => {
    const r = f(s);
    r.onsuccess = () => ok(r.result);
    r.onerror = () => no(r.error);
  });
};
export const chats = async () => (await run<Chat[]>("readonly", (s) => s.getAll())).sort((a, b) => b.updated - a.updated);
export const keep = (c: Chat) => run("readwrite", (s) => s.put(c));
export const drop = (id: string) => run("readwrite", (s) => s.delete(id));

export const saved = (): Saved | null => {
  try {
    return JSON.parse(localStorage.getItem("link") ?? "null");
  } catch {
    return null;
  }
};
export const save = (s: Saved | null) => (s ? localStorage.setItem("link", JSON.stringify(s)) : localStorage.removeItem("link"));
export const newId = () => [...crypto.getRandomValues(new Uint8Array(12))].map((b) => b.toString(16).padStart(2, "0")).join("");
