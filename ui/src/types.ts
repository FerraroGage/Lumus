export type Role = "chat" | "code" | "image" | "video" | "speech" | "listen" | "embed";
/** A model with a character of its own. */
export interface OwnModel { id: string; name: string; base: string | null; prompt: string; temperature: number | null }
export type Fit = "great" | "slow" | "no";
export type Backend = "auto" | "vulkan" | "cuda" | "cpu";

export interface ModelFile { repo: string; path: string; kind: "model" | "vision" | "vae" | "encoder" | "sound" | "connectors" | "part"; size: number }
export interface Model {
  id: string; name: string; maker: string; summary: string; roles: Role[]; uncensored: boolean; license: string; params: string;
  moe: boolean; looped: boolean; waits: boolean; maxContext: number; files: ModelFile[]; custom: boolean; externalPath: string | null;
  image: { steps: number; cfg: number; width: number; height: number; fromPicture: boolean } | null;
  size: number; needMb: number; fit: Fit; installed: boolean; ahead: boolean; tuned: Tuned | null;
}
/** Words per second, reading and writing. */
export interface Pace { read: number; write: number }
export interface Tuned { before: Pace; after: Pace; tune: { ahead: number; batch: number; smallMemory: boolean; expertCache: boolean } }
export interface Tuning { model: string; done: number; of: number; text: string; first: Pace | null; best: Pace | null }
export interface Fact { id: string; text: string; created: number }
export interface Named { id: string; name: string }
export interface Joined { id: string; model: string; models: Named[]; url: string | null }
/** An AI service on the internet. */
export interface Service { id: string; name: string; kind: "chat" | "voice"; keys: string; about: string; privacy: string; ownAddress: boolean; joined: Joined | null; resting: number | null }
export interface PhoneView { on: boolean; away: boolean; code: string | null; link: string | null; open: boolean; trouble: string | null; seen: number | null; name: string | null }
export type Motion = "full" | "calm" | "off";
export interface Look { color: string; accent: string | null; letters: "serif" | "sans"; size: number; motion: Motion; lamp: boolean; speed: boolean }
export interface Shortcut { name: string; text: string }
export type Effort = "auto" | "low" | "medium" | "high";
export type Doing = "load" | "read" | "think" | "write" | "plan" | "draw" | "film" | "speak" | "browse" | "connect" | "run" | "download" | "wait";
export type ConnectorKind = { type: "browser" } | { type: "claude" } | { type: "http"; url: string; token: boolean } | { type: "local"; command: string; args: string[] };
export interface ConnectorView { id: string; name: string; about: string; kind: ConnectorKind; own: boolean; state: "off" | "on" | "again" }
export interface Find { repo: string; name: string; maker: string; role: Role; uncensored: boolean; why: string; created: string; downloads: number; file: HubFile; vision: { path: string; size: number } | null; fit: "great" | "slow" | "no"; size: number }
export interface Can { editFiles: boolean; runCommands: boolean; draw: boolean; film: boolean; speak: boolean; changePrompt: boolean }
export interface Free { commands: boolean; prompt: boolean; sites: boolean; all: boolean }
export interface Device { id: string; name: string }
/** `mic` is what Lumus found when `auto` is on, and what the user picked when it is off. Empty means what Windows uses. */
export interface SoundSet { auto: boolean; mic: Device | null; speaker: Device | null }
export interface Live { on: boolean; wake: boolean; model: string | null }
export interface Settings {
  theme: "system" | "light" | "dark"; look: Look; enterSends: boolean; lastChat: boolean; readAnswers: boolean; blink: boolean; modelsDir: string; projectsDir: string; backend: Backend;
  conductor: string | null; coder: string | null; image: string | null; video: string | null; speech: string | null; voice: number;
  context: number; claudeContext: number; editMode: "ask" | "auto"; thinking: Effort; instructions: string; chatPrompt: string; codePrompt: string;
  can: Can; free: Free; live: Live; sound: SoundSet; wholePc: boolean; askMe: boolean; team: boolean; cards: "share" | "apart" | "one"; mainCard: string | null; keepReady: boolean; readyGb: number; sizes: { on: boolean; quick: string | null; strong: string | null }; writeAhead: boolean; smallMemory: boolean; getReady: boolean; memory: boolean; shelf: string[]; shortcuts: Shortcut[]; compare: string[]; cloud: "picked" | "hard" | "all"; phone: { on: boolean; away: boolean }; browser: string | null; unseen: boolean; teamLead: string | null; teamHelpers: string[]; idleMinutes: number;
  ownModels: OwnModel[]; own: string | null; network: boolean; ollama: boolean;
  gatewayPort: number; gatewayToken: string; hfToken: string; checkUpdates: boolean; findModels: boolean; setupDone: boolean;
}
export interface Picks { conductor: string | null; coder: string | null; image: string | null; video: string | null; speech: string | null; listen: string | null; embed: string | null }
export interface Download {
  id: string; name: string; status: "queued" | "downloading" | "checking" | "paused" | "failed" | "done";
  done: number; total: number; speed: number; error: string | null;
}
export interface Overview {
  version: string;
  hardware: { cpu: string; threads: number; ramMb: number; gpus: { id: string; name: string; vendor: string; vramMb: number }[] };
  settings: Settings; models: Model[];
  engines: { engine: "text" | "image" | "speech"; tag: string; backend: Backend; exe: string }[];
  downloads: Download[]; loaded: string | null; ready: string[]; remote: { model: string; context: number; vision: boolean; gpu: string | null; idle: number; up: boolean } | null; inUse: Picks; starter: Picks; starterUncensored: Picks;
  freeSpace: number | null; canSee: boolean; connectors: ConnectorView[]; finds: { checked: number; list: Find[] }; finding: boolean; tuning: Tuning | null; pair: { quick: string; strong: string } | null; memories: Fact[]; services: Service[]; phone: PhoneView; browsers: { id: string; name: string }[]; chatPrompt: string; codePrompt: string; dataDir: string; gatewayError: string | null; ollamaError: string | null; networkAddress: string | null;
}
export interface ImageInfo { kind: "image" | "video" | "audio"; seconds: number; path: string; prompt: string; negative: string; model: string; width: number; height: number; steps: number; seed: number; created: number }
export type ToolStatus = "running" | "waiting" | "done" | "failed" | "denied";
export interface Ask { question: string; options: string[]; many: boolean; answer: string }
export type Part =
  | { type: "text"; text: string }
  | { type: "thinking"; text: string }
  | { type: "handoff"; to: Role | "team" | "connect" | "compare"; model: string }
  | { type: "step"; title: string; job: string; model: string; status: "running" | "done" | "failed"; output: string }
  | { type: "tool"; id: string; name: string; title: string; status: ToolStatus; output: string; diff: string | null }
  | ({ type: "image" } & ImageInfo)
  | { type: "offer"; role: Role; status: "waiting" | "downloading" | "done" | "declined"; options: { id: string; name: string; summary: string; size: number; fit: Fit; uncensored: boolean }[]; chosen: string | null; plan: object | null }
  | { type: "question"; id: string; status: "waiting" | "done" | "skipped"; asks: Ask[] }
  | { type: "attachment"; name: string; kind: "image" | "file"; path: string }
  | { type: "error"; text: string; hint: string | null };
export interface Message { id: string; role: "user" | "assistant"; parts: Part[]; created: number; model: string | null; changed: string[]; undone: boolean; stats?: { first: number; seconds: number; tokens: number; speed: number } | null }
export interface Chat { id: string; title: string; project: string | null; created: number; updated: number; pinned?: boolean; messages: Message[] }
export interface ChatInfo { id: string; title: string; project: string | null; updated: number; pinned?: boolean }
export interface Found { id: string; title: string; updated: number; text: string }
export interface ClaudeStatus { installed: boolean; canAdd: boolean; version: string | null; path: string | null; toolsAdded: boolean; toolsStale: boolean }
export interface Update { version: string; notes: string; url: string; automatic: boolean }
export interface HubRepo { id: string; downloads: number; likes: number; gated: boolean }
export interface HubFile { path: string; size: number; kind: "model" | "vision"; more: { path: string; size: number }[] }

export type CoreEvent =
  | { type: "message"; chat: string; message: Message }
  | { type: "part"; chat: string; message: string; index: number; part: Part }
  | { type: "delta"; chat: string; message: string; index: number; text: string }
  | { type: "turnDone"; chat: string; message: Message; project: string | null }
  | { type: "status"; chat: string; doing: Doing; text: string }
  | { type: "project"; chat: string; path: string }
  | { type: "files"; chat: string }
  | { type: "drawing"; chat: string | null; step: number; steps: number }
  | { type: "drawn"; image: ImageInfo }
  | { type: "downloads"; items: Download[] }
  | { type: "changed" }
  | { type: "resumed"; chat: Chat }
  | { type: "tuning"; now: Tuning }
  | { type: "updateReady"; update: Update }
  | { type: "updating"; done: number; total: number };
