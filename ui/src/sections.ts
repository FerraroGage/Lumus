import { signal } from "@preact/signals";
import { page } from "./state";
import type { IconName } from "./icons";

export type Section = "look" | "chat" | "speed" | "memory" | "rights" | "sound" | "live" | "team" | "programs" | "files" | "about";
export const SECTIONS: { id: Section; name: string; icon: IconName }[] = [
  { id: "look", name: "Look and feel", icon: "brush" },
  { id: "chat", name: "Chat", icon: "chat" },
  { id: "speed", name: "Speed and hardware", icon: "bolt" },
  { id: "memory", name: "Memory and notes", icon: "brain" },
  { id: "rights", name: "What the AI may do", icon: "shield" },
  { id: "sound", name: "Sound", icon: "mic" },
  { id: "live", name: "Live mode", icon: "speech" },
  { id: "team", name: "Team", icon: "team" },
  { id: "programs", name: "Other programs", icon: "terminal" },
  { id: "files", name: "Files and folders", icon: "folder" },
  { id: "about", name: "About and updates", icon: "info" },
];
/** Which part of the settings is open. */
export const section = signal<Section>("look");
export const goTo = (s: Section) => { section.value = s; page.value = "settings"; };
