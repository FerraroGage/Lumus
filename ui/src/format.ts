export function size(bytes: number): string {
  if (bytes >= 1e9) return `${(bytes / 1e9).toFixed(1)} GB`;
  if (bytes >= 1e6) return `${Math.round(bytes / 1e6)} MB`;
  return `${Math.max(1, Math.round(bytes / 1e3))} KB`;
}
export const gb = (mb: number) => `${Math.round(mb / 1024)} GB`;
export function left(done: number, total: number, speed: number): string {
  if (!speed || total <= done) return "";
  const s = (total - done) / speed;
  if (s < 60) return "under a minute left";
  if (s < 3600) return `${Math.round(s / 60)} min left`;
  return `${Math.floor(s / 3600)} h ${Math.round((s % 3600) / 60)} min left`;
}
export function when(ms: number, now = Date.now()): "Today" | "Yesterday" | "This week" | "Older" {
  const d = new Date(now);
  d.setHours(0, 0, 0, 0);
  if (ms >= d.getTime()) return "Today";
  if (ms >= d.getTime() - 864e5) return "Yesterday";
  if (ms >= d.getTime() - 6 * 864e5) return "This week";
  return "Older";
}
export const base = (path: string) => path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? path;
export const count = (n: number) => (n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1e3 ? `${Math.round(n / 1e3)}k` : String(n));
