import "@fontsource/jetbrains-mono/latin-400.css";
import "./style.css";
import { render } from "preact";
import { effect } from "@preact/signals";
import { App } from "./app";
import { boot, settings } from "./state";

const dark = matchMedia("(prefers-color-scheme: dark)");
const paint = () => {
  const t = settings.value?.theme ?? "system";
  document.documentElement.dataset.theme = t === "system" ? (dark.matches ? "dark" : "light") : t;
};
effect(paint);
dark.addEventListener("change", paint);
document.addEventListener("contextmenu", (e) => {
  const t = e.target as HTMLElement;
  if (!t.closest("input, textarea, .selectable") && !getSelection()?.toString()) e.preventDefault();
});
// A file dropped outside the composer would otherwise replace the whole app.
for (const n of ["dragover", "drop"]) document.addEventListener(n, (e) => e.preventDefault());

render(<App />, document.getElementById("app")!);
void boot();
