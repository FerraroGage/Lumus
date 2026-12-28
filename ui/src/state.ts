declare const __VERSION__: string;
import { signal, computed, batch } from "@preact/signals";
import { invoke, convertFileSrc } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { cost } from "./markdown";
import { leave } from "./motion";
import type { Doing, Chat, ChatInfo, CoreEvent, Download, ImageInfo, Message, Model, Overview, Role, Settings, Tuning, Update } from "./types";

export type Page = "chat" | "library" | "models" | "connect" | "settings";

export const page = signal<Page>("chat");
export const overview = signal<Overview | null>(null);
export const downloads = signal<Download[]>([]);
export const chats = signal<ChatInfo[]>([]);
export const current = signal<Chat | null>(null);
export const status = signal<Record<string, { doing: Doing; text: string; since: number }>>({});
export const busy = signal<Set<string>>(new Set());
export const pictures = signal<ImageInfo[]>([]);
export const drawing = signal<{ step: number; steps: number } | null>(null);
export const update = signal<Update | null>(null);
export const updateReady = signal(false);
export const updating = signal<{ done: number; total: number } | null>(null);
export const filesTick = signal(0);
export const pendingProject = signal<string | null>(null);
export const startError = signal<string | null>(null);

export interface Toast { id: number; text: string; bad: boolean; out?: boolean; action?: { label: string; run: () => void } }
export const toasts = signal<Toast[]>([]);
let toastId = 0;
export function toast(text: string, bad = false, action?: Toast["action"]) {
  const id = ++toastId;
  toasts.value = [...toasts.value.slice(-2), { id, text, bad, action }];
  setTimeout(() => dismiss(id), bad ? 9000 : 4500);
}
export const dismiss = (id: number) => {
  if (!toasts.value.some((t) => t.id === id && !t.out)) return;
  toasts.value = toasts.value.map((t) => (t.id === id ? { ...t, out: true } : t));
  leave(160, () => (toasts.value = toasts.value.filter((t) => t.id !== id)));
};

export const call = <T = void>(cmd: string, args?: Record<string, unknown>) => invoke<T>(cmd, args);

/** Runs a command and shows its error as a toast. Resolves to undefined when it failed. */
export async function act<T = void>(cmd: string, args?: Record<string, unknown>): Promise<T | undefined> {
  try {
    return await call<T>(cmd, args);
  } catch (e) {
    toast(String(e), true);
    return undefined;
  }
}

export const src = (path: string) => convertFileSrc(path);
export const answerOffer = (chat: string, message: string, model: string | null) => act("answer_offer", { chat, message, model });
export const settings = computed(() => overview.value?.settings ?? null);
export const models = computed(() => overview.value?.models ?? []);
export const installed = computed(() => models.value.filter((m) => m.installed));
export const byId = (id: string | null | undefined): Model | undefined => models.value.find((m) => m.id === id);
export const downloadOf = (id: string) => downloads.value.find((d) => d.id === id);
export const activeDownloads = computed(() => downloads.value.filter((d) => d.status === "downloading" || d.status === "queued" || d.status === "checking"));

/** What the window showed last time, without anything secret, so it is there at once the next time. */
const SHOWN = "lumus.shown";
function keepShown(o: Overview) {
  const s = { ...o.settings, gatewayToken: "", hfToken: "", instructions: "" };
  const thin: Overview = { ...o, settings: s, downloads: [], loaded: null, ready: [], tuning: null, memories: [], phone: { ...o.phone, code: null, link: null }, finds: { checked: 0, list: [] }, finding: false };
  try { localStorage.setItem(SHOWN, JSON.stringify(thin)); } catch { /* Only makes the next start a little slower. */ }
}
/** False while the page still shows what was there last time. */
export const fresh = signal(false);
export function showLast() {
  try {
    const o = JSON.parse(localStorage.getItem(SHOWN) ?? "null") as Overview | null;
    if (o?.version === __VERSION__ && o.settings.setupDone) overview.value = o;
  } catch { /* Then it waits for the real one. */ }
}
let kept = 0;
let saving = 0;
export const refresh = async () => {
  const o = await call<Overview>("overview");
  fresh.value = true;
  clearTimeout(kept);
  kept = window.setTimeout(() => keepShown(o), 800);
  batch(() => {
    // A change that is still on its way stays on the screen, or the next one would undo it.
    overview.value = saving && overview.value ? { ...o, settings: overview.value.settings } : o;
    downloads.value = o.downloads;
    tuning.value = o.tuning;
  });
};
export const loadChats = async () => (chats.value = await call<ChatInfo[]>("chats"));
export const loadPictures = async () => (pictures.value = await call<ImageInfo[]>("image_list"));

export async function saveSettings(patch: Partial<Settings>) {
  if (!fresh.value) await refresh();
  const s = settings.value;
  if (!s) return;
  // Shown at once. The refresh puts it right if it could not be saved.
  const next = { ...s, ...patch };
  const inUse = { ...overview.value!.inUse };
  for (const k of ["conductor", "coder", "image", "video", "speech"] as const) if (patch[k] && byId(patch[k])?.installed) inUse[k] = patch[k];
  overview.value = { ...overview.value!, settings: next, inUse };
  saving++;
  await act("set_settings", { settings: next });
  saving--;
  await refresh();
}

export const tuning = signal<Tuning | null>(null);
/** Small events for the lamp: how hard something pushed it. */
export const push = signal({ n: 0, by: 0 });
export const nudge = (by: number) => (push.value = { n: push.value.n + 1, by });

const LAST = "lumus.chat";
export async function openChat(id: string, quiet = false) {
  const c = quiet ? await call<Chat>("chat", { id }).catch(() => undefined) : await act<Chat>("chat", { id });
  if (!c) return quiet ? void localStorage.removeItem(LAST) : void loadChats();
  // A running answer is only on disk every few seconds, so keep the copy built from events.
  const l = live.get(id);
  if (l && busy.value.has(id)) c.messages = [...c.messages.filter((m) => m.id !== l.id), l];
  batch(() => {
    current.value = c;
    page.value = "chat";
  });
  localStorage.setItem(LAST, id);
}

export function newChat(project: string | null = null) {
  batch(() => {
    current.value = null;
    pendingProject.value = project;
    page.value = "chat";
  });
  localStorage.removeItem(LAST);
  setTimeout(() => document.getElementById("composer")?.focus(), 0);
}

export type Way = Role | "team" | "connect" | "compare" | null;
export interface Queued { text: string; files: string[]; route: Way }
const QUEUE = "lumus.queue";
/** Messages that wait for their turn, by chat. */
export const queue = signal<Record<string, Queued[]>>((() => { try { return JSON.parse(localStorage.getItem(QUEUE) ?? "{}"); } catch { return {}; } })());
export function setQueue(chat: string, list: Queued[]) {
  const { [chat]: _old, ...rest } = queue.value;
  queue.value = list.length ? { ...rest, [chat]: list } : rest;
  localStorage.setItem(QUEUE, JSON.stringify(queue.value));
}
/** Sends the message that has waited longest. */
export async function sendNext(chat: string) {
  const [first, ...rest] = queue.value[chat] ?? [];
  if (!first || busy.value.has(chat)) return;
  setQueue(chat, rest);
  const c = await act<Chat>("send", { chat, text: first.text, files: first.files, project: null, route: first.route });
  if (!c) setQueue(chat, [first, ...(queue.value[chat] ?? [])]);
  else if (current.value?.id === chat) started(c);
  else busy.value = new Set([...busy.value, chat]);
}

export async function send(text: string, files: string[], route: Way): Promise<boolean> {
  const c = await act<Chat>("send", { chat: current.value?.id ?? null, text, files, project: current.value ? null : pendingProject.value, route });
  if (!c) return false;
  started(c);
  return true;
}
export async function retry(route: Way = null, model: string | null = null) {
  const id = current.value?.id;
  const c = id && (await act<Chat>("retry", { chat: id, route, model }));
  if (c) started(c);
}
export async function edit(message: string, text: string): Promise<boolean> {
  const id = current.value?.id;
  const c = id && (await act<Chat>("edit", { chat: id, message, text }));
  if (c) started(c);
  return !!c;
}
export async function fork(message: string) {
  const id = current.value?.id;
  const c = id && (await act<Chat>("fork", { chat: id, message }));
  if (!c) return;
  await loadChats();
  await openChat(c.id);
  toast("This is a copy. The first chat stays as it was.");
}
function started(c: Chat) {
  nudge(1);
  const l = live.get(c.id);
  if (l) c.messages = [...c.messages, l];
  batch(() => {
    busy.value = new Set([...busy.value, c.id]);
    current.value = c;
    pendingProject.value = null;
  });
  localStorage.setItem(LAST, c.id);
  void loadChats();
  // A very quick answer can be finished before this runs.
  void call<string[]>("busy").then((b) => {
    if (b.includes(c.id)) return;
    busy.value = new Set(b);
    if (current.value?.id === c.id) void openChat(c.id);
  });
}

/** Answers being written, by chat. Kept for every chat so switching back shows all of it. */
const live = new Map<string, Message>();
let frame = 0;
const dirty = new Set<string>();
function redraw(chat: string) {
  dirty.add(chat);
  if (frame) return;
  frame = 1;
  const draw = () => {
    frame = 0;
    const c = current.value;
    if (c && dirty.has(c.id)) {
      const m = live.get(c.id);
      if (m) current.value = { ...c, messages: [...c.messages.filter((x) => x.id !== m.id), { ...m, parts: [...m.parts] }] };
    }
    dirty.clear();
  };
  // A long answer takes a while to lay out again. Leave time in between for clicks and scrolling.
  const rest = cost.last > 4 ? Math.min(250, cost.last * 4) : 0;
  if (rest) setTimeout(() => requestAnimationFrame(draw), rest);
  else requestAnimationFrame(draw);
}

/** The core lets go of a chat a moment after it said so. */
async function whenFree(chat: string) {
  for (let i = 0; i < 40; i++) {
    if (!(await call<string[]>("busy")).includes(chat)) return sendNext(chat);
    await new Promise((r) => setTimeout(r, 100));
  }
}

/** The answer that was finished last, for reading it aloud. */
export const done = signal<Message | null>(null);

let refreshTimer: ReturnType<typeof setTimeout> | undefined;
function handle(e: CoreEvent) {
  switch (e.type) {
    case "message":
      live.set(e.chat, e.message);
      busy.value = new Set([...busy.value, e.chat]);
      redraw(e.chat);
      break;
    case "part": {
      const m = live.get(e.chat);
      if (m?.id === e.message) {
        m.parts[e.index] = e.part;
        redraw(e.chat);
      } else if (current.value?.id === e.chat) {
        // A finished message changed, such as an answered download question.
        const c = current.value;
        current.value = { ...c, messages: c.messages.map((x) => (x.id === e.message ? { ...x, parts: x.parts.map((p, i) => (i === e.index ? e.part : p)) } : x)) };
      }
      break;
    }
    case "delta": {
      const p = live.get(e.chat)?.parts[e.index];
      if (p && (p.type === "text" || p.type === "thinking")) live.get(e.chat)!.parts[e.index] = { ...p, text: p.text + e.text };
      redraw(e.chat);
      break;
    }
    case "turnDone": {
      live.delete(e.chat);
      const b = new Set(busy.value);
      b.delete(e.chat);
      const { [e.chat]: _gone, ...rest } = status.value;
      batch(() => {
        busy.value = b;
        status.value = rest;
        const c = current.value;
        if (c?.id === e.chat) current.value = { ...c, project: e.project, messages: [...c.messages.filter((m) => m.id !== e.message.id), e.message] };
        filesTick.value++;
      });
      nudge(-0.6);
      void loadChats();
      if (settings.value?.readAnswers && page.value === "chat" && current.value?.id === e.chat) done.value = e.message;
      // After a stop, a problem or an open question about a model, the rest waits until the user says so.
      const end = e.message.parts.at(-1);
      if (queue.value[e.chat] && end && end.type !== "error" && end.type !== "offer") setTimeout(() => void whenFree(e.chat), 50);
      break;
    }
    case "status": {
      // The clock runs on while the same kind of work goes on, such as from one drawing step to the next.
      const was = status.value[e.chat];
      status.value = { ...status.value, [e.chat]: { doing: e.doing, text: e.text, since: was?.doing === e.doing ? was.since : Date.now() } };
      break;
    }
    case "project":
      if (current.value?.id === e.chat) current.value = { ...current.value, project: e.path };
      break;
    case "files":
      if (current.value?.id === e.chat) filesTick.value++;
      break;
    case "drawing":
      if (!e.chat) drawing.value = { step: e.step, steps: e.steps };
      break;
    case "drawn":
      pictures.value = [e.image, ...pictures.value.filter((p) => p.path !== e.image.path)];
      break;
    case "downloads": {
      const was = downloads.value;
      downloads.value = e.items;
      for (const d of e.items) {
        const before = was.find((w) => w.id === d.id)?.status;
        if (before && before !== d.status && settings.value?.setupDone) {
          if (d.status === "done") toast(`${d.name} is ready to use.`);
          if (d.status === "failed") toast(`${d.name}: ${d.error}`, true, { label: "Try again", run: () => void act("download_action", { id: d.id, action: "resume" }) });
        }
      }
      break;
    }
    case "changed":
      clearTimeout(refreshTimer);
      refreshTimer = setTimeout(() => void refresh(), 120);
      break;
    case "resumed": {
      const l = live.get(e.chat.id);
      if (current.value?.id === e.chat.id) current.value = { ...e.chat, messages: l ? [...e.chat.messages, l] : e.chat.messages };
      else toast(`Working on "${e.chat.title}" again.`, false, { label: "Open", run: () => void openChat(e.chat.id) });
      break;
    }
    case "updateReady":
      update.value = e.update;
      updateReady.value = true;
      break;
    case "tuning":
      tuning.value = e.now;
      break;
    case "updating":
      updating.value = e;
      break;
  }
}

export async function boot() {
  try {
    const last = localStorage.getItem(LAST);
    await listen<CoreEvent>("core", (e) => handle(e.payload));
    // The chat does not wait for the rest.
    const early = last && settings.value?.lastChat ? openChat(last, true) : null;
    void loadPictures();
    await Promise.all([refresh(), loadChats()]);
    busy.value = new Set(await call<string[]>("busy"));
    await early;
    if (!early && settings.value?.lastChat && last && chats.value.some((c) => c.id === last)) await openChat(last);
    if (settings.value?.checkUpdates) {
      call<Update | null>("check_update").then((u) => (update.value = u), () => {});
    }
  } catch (e) {
    startError.value = String(e);
  }
}
