import "@fontsource/jetbrains-mono/latin-400.css";
import "./style.css";
import { render } from "preact";
import { effect } from "@preact/signals";
import { App } from "./app";
import { paint } from "./look";
import { boot, showLast } from "./state";

// The window opens as it was left, and fills in what changed a moment later.
showLast();
effect(paint);
document.addEventListener("contextmenu", (e) => {
  const t = e.target as HTMLElement;
  if (!t.closest("input, textarea, .selectable") && !getSelection()?.toString()) e.preventDefault();
});
// A file dropped outside the composer would otherwise replace the whole app.
for (const n of ["dragover", "drop"]) document.addEventListener(n, (e) => e.preventDefault());

document.documentElement.classList.add("opening");
setTimeout(() => document.documentElement.classList.remove("opening"), 700);
render(<App />, document.getElementById("app")!);
void boot();
