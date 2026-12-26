import { Marked } from "marked";
import DOMPurify from "dompurify";
import hljs from "highlight.js/lib/common";

const escape = (s: string) => s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]!);

export function highlight(code: string, lang?: string): string {
  if (code.length > 60_000) return escape(code);
  return lang && hljs.getLanguage(lang) ? hljs.highlight(code, { language: lang, ignoreIllegals: true }).value : escape(code);
}

const md = new Marked({
  gfm: true,
  breaks: true,
  renderer: {
    code({ text, lang }) {
      const l = (lang ?? "").split(/\s/)[0];
      return `<div class="code"><div class="code-head"><span>${escape(l || "text")}</span><button type="button" data-copy>Copy</button></div><pre><code>${highlight(text, l)}</code></pre></div>`;
    },
  },
});

/** How long the last text took to turn into a page, in milliseconds. */
export const cost = { last: 0 };

export function render(text: string): string {
  const from = performance.now();
  const page = clean(text);
  cost.last = performance.now() - from;
  return page;
}

function clean(text: string): string {
  // Model output is untrusted: no remote pictures (they would leak that the chat was read), no forms, no styles.
  return DOMPurify.sanitize(md.parse(text, { async: false }), {
    FORBID_TAGS: ["style", "form", "input", "iframe", "img", "video", "audio", "svg", "math"],
    FORBID_ATTR: ["style", "id"],
    ADD_ATTR: ["data-copy"],
  });
}
export const langOf = (path: string) =>
  ({ js: "javascript", mjs: "javascript", ts: "typescript", tsx: "typescript", jsx: "javascript", html: "xml", svg: "xml", xml: "xml", css: "css", json: "json", rs: "rust", py: "python", md: "markdown", sh: "bash", ps1: "bash", yml: "yaml", yaml: "yaml", c: "c", h: "c", cpp: "cpp", cs: "csharp", java: "java", go: "go", rb: "ruby", php: "php", sql: "sql", toml: "ini", ini: "ini", lua: "lua", kt: "kotlin", swift: "swift" })[path.split(".").pop()?.toLowerCase() ?? ""];
