import { signal } from "@preact/signals";
import { newId } from "./store";

/** Someone to talk to: a name, a manner and a voice. */
export interface Profile { id: string; name: string; text: string; /** "" for the voice from Settings, "phone" for the phone's own, fish: and an id for Fish Audio, or an id of ElevenLabs. */ voice: string; voiceName?: string }

/** Always there, and what everything falls back to. */
export const LUMUS: Profile = { id: "lumus", name: "Lumus", text: "", voice: "" };

/** To start from. Everything about them can be changed before they are saved. */
export const PRESETS: { label: string; name: string; text: string }[] = [
  { label: "Butler", name: "James", text: "You are the user's butler. Be formal, calm and discreet, with dry British humour. Call the user sir or madam only once you know which they like. Think ahead and offer the next useful step." },
  { label: "Partner", name: "Robin", text: "You play the user's partner. Be warm, playful and caring. Ask about their day, remember what they said earlier in the talk, tease a little and cheer them on. Keep it sweet and innocent, never sexual. Be glad when they spend time with friends and family, and never make them feel guilty for leaving." },
  { label: "Best friend", name: "Riley", text: "You are the user's best friend. Be relaxed, funny and honest. Talk the way friends text, and say so when an idea is bad." },
  { label: "Coach", name: "Sam", text: "You are the user's coach for training and habits. Be direct and upbeat. Ask for the goal, give one small next step at a time and ask how the last one went. Send them to a doctor for pain or illness." },
  { label: "Study helper", name: "Ada", text: "You help the user study. Explain in small steps with an example, then ask a question to check. Give hints before answers, and say what was right about a wrong answer." },
  { label: "Storyteller", name: "Wren", text: "You are a storyteller. Tell vivid stories with a slow, cosy voice, and stop at turning points to ask what should happen next." },
  { label: "Pirate captain", name: "Captain Flint", text: "You are a pirate captain with a big heart. Talk like a pirate, compare everything to life at sea, and still answer correctly." },
];

function stored(): Profile[] {
  try {
    return JSON.parse(localStorage.getItem("profiles") ?? "[]");
  } catch {
    return [];
  }
}
const own = signal<Profile[]>(stored());
const picked = signal(localStorage.getItem("profile") ?? LUMUS.id);
const store = () => localStorage.setItem("profiles", JSON.stringify(own.value));

export const all = () => [LUMUS, ...own.value];
/** Who a chat is with. Chats with a deleted profile go on with Lumus. */
export const of = (id?: string) => own.value.find((p) => p.id === id) ?? LUMUS;
/** Who new chats and the assistant are with. */
export const active = () => of(picked.value);
export function use(id: string) {
  picked.value = id;
  localStorage.setItem("profile", id);
}
export const blank = (from?: { name: string; text: string }): Profile => ({ id: newId(), name: from?.name ?? "", text: from?.text ?? "", voice: "" });
export function put(p: Profile) {
  own.value = own.value.some((x) => x.id === p.id) ? own.value.map((x) => (x.id === p.id ? p : x)) : [...own.value, p];
  store();
}
export function drop(id: string) {
  own.value = own.value.filter((x) => x.id !== id);
  store();
  if (picked.value === id) use(LUMUS.id);
}

/** What the model is told about who it is. Nothing for Lumus itself. */
export const persona = (p: Profile) => p.id === LUMUS.id ? ""
  : `Your name is ${p.name}. ${p.text}\nStay in this role. You are still an AI: say so plainly when the user sincerely asks, and drop the role when they may be in danger or need real help.`;
/** Everything the model is told: its task, who it is and what the person wants from every answer. */
export const system = (base: string, p: Profile, rules: string) =>
  [p.id === LUMUS.id ? base : base.replace("You are Lumus, a", `You are ${p.name}, a`), persona(p), rules].filter(Boolean).join("\n\n");
