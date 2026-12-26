// Runs inside the page the user allowed. Lists what a person would see, with a number for
// everything that can be used, and acts on those numbers.
(() => {
  const act = ACT, arg = ARG;
  const say = (o) => JSON.stringify({ url: location.href, title: document.title, ...o });
  const clean = (s) => (s || "").replace(/\s+/g, " ").trim();
  const seen = (e) => {
    const r = e.getBoundingClientRect(), s = getComputedStyle(e);
    return s.visibility !== "hidden" && s.display !== "none" && s.opacity !== "0" && r.width > 0 && r.height > 0;
  };
  const USE = "a[href],button,input:not([type=hidden]),select,textarea,summary,[contenteditable=''],[contenteditable=true],[role=button],[role=link],[role=checkbox],[role=radio],[role=tab],[role=menuitem],[role=option],[role=switch],[role=textbox],[role=combobox]";
  const secret = (e) => {
    const all = [e.type, e.autocomplete, e.name, e.id, e.placeholder, e.getAttribute("aria-label")].join(" ").toLowerCase();
    return e.type === "password" || /\bcc-|one-time-code|passw|passcode|card.?(num|no)|cvv|cvc|security.?code|\bpin\b|\bssn\b|iban/.test(all);
  };
  const label = (e) => {
    const by = e.getAttribute("aria-labelledby");
    const byText = by && by.split(/\s+/).map((i) => document.getElementById(i)?.textContent).join(" ");
    const pic = e.querySelector?.("img[alt],svg[aria-label]");
    return clean(e.getAttribute("aria-label") || byText || e.labels?.[0]?.innerText || (e.matches("input,textarea,select") ? "" : e.innerText) ||
      e.placeholder || e.title || (e.type === "submit" ? e.value : "") || pic?.alt || pic?.getAttribute("aria-label") || e.name).slice(0, 120);
  };
  const describe = (e) => {
    const t = e.tagName, y = e.type, name = JSON.stringify(label(e));
    if (e.disabled) return `button ${name} (not available)`;
    if (y === "checkbox" || y === "radio") return `${y} ${name}${e.checked ? " (on)" : ""}`;
    if (t === "SELECT") return `list ${name} = ${JSON.stringify(clean(e.selectedOptions[0]?.text))}, choices: ${[...e.options].slice(0, 15).map((o) => clean(o.text)).join(" | ")}`;
    if (t === "TEXTAREA" || e.isContentEditable || (t === "INPUT" && !/^(button|submit|reset|image|file)$/.test(y))) {
      if (secret(e)) return `private box ${name} (only the user may fill this in)`;
      return `text box ${name}${e.value ? ` = ${JSON.stringify(clean(e.value).slice(0, 80))}` : ""}`;
    }
    if (y === "file") return `file picker ${name} (only the user can use this)`;
    return `${t === "A" || e.getAttribute("role") === "link" ? "link" : "button"} ${name}`;
  };
  const look = () => {
    const things = [], out = [];
    let line = "";
    const end = () => { if (clean(line)) out.push(clean(line)); line = ""; };
    const walk = (n) => {
      if (out.length > 4000) return;
      if (n.nodeType === 3) { line += n.nodeValue.replace(/\s+/g, " "); return; }
      if (n.nodeType !== 1 && n.nodeType !== 11) return;
      if (n.nodeType === 1) {
        if (/^(SCRIPT|STYLE|NOSCRIPT|TEMPLATE|SVG|HEAD)$/i.test(n.tagName)) return;
        const s = getComputedStyle(n);
        if (s.display === "none" || s.visibility === "hidden" || n.getAttribute("aria-hidden") === "true") return;
        if (n.matches(USE) && seen(n)) {
          end();
          things.push(n);
          out.push(`[${things.length}] ${describe(n)}`);
          return;
        }
        const block = !/^inline/.test(s.display);
        if (block) end();
        const h = /^H([1-6])$/.exec(n.tagName);
        if (h) line = "#".repeat(+h[1]) + " ";
        if (n.tagName === "IMG" && n.alt) line += ` (picture: ${clean(n.alt).slice(0, 100)}) `;
        if (n.shadowRoot) walk(n.shadowRoot);
        n.childNodes.forEach(walk);
        if (/^T[DH]$/.test(n.tagName)) line += " | "; else if (block) end();
        return;
      }
      n.childNodes.forEach(walk);
    };
    if (document.body) walk(document.body);
    end();
    window.__lumus = things;
    return out.join("\n");
  };
  if (act === "read") return say({ text: look() });
  const e = window.__lumus?.[arg.number - 1];
  if (!e || !e.isConnected) return say({ error: "There is no such number on the page any more. Read the page again." });
  if (act === "name") return say({ text: describe(e) });
  if (act === "target") return say({ text: e.closest("a")?.href || "" });
  e.scrollIntoView({ block: "center" });
  if (act === "click" || act === "download") {
    // Files that a browser can show, such as a PDF, would open instead.
    if (act === "download") e.closest("a")?.setAttribute("download", "");
    if (e.type === "file") return say({ error: "Only the user can pick a file." });
    // Stay in this tab, so the next look shows where the click led.
    e.closest("a")?.removeAttribute("target");
    e.form?.removeAttribute("target");
    window.open = (u) => { if (u) location.href = u; return null; };
    setTimeout(() => { e.focus?.(); e.click(); }, 0);
    return say({});
  }
  if (act === "type") {
    if (secret(e)) return say({ error: "This box is private. Ask the user to fill it in themselves, and use show_window so they can." });
    const text = String(arg.text ?? "");
    e.focus();
    if (e.tagName === "SELECT") {
      const o = [...e.options].find((o) => clean(o.text).toLowerCase() === clean(text).toLowerCase());
      if (!o) return say({ error: "That is not one of the choices." });
      e.value = o.value;
    } else if (e.isContentEditable) {
      document.getSelection().selectAllChildren(e);
      document.execCommand("insertText", false, text);
    } else if (e.matches("input,textarea")) {
      const proto = e.tagName === "TEXTAREA" ? HTMLTextAreaElement : HTMLInputElement;
      Object.getOwnPropertyDescriptor(proto.prototype, "value").set.call(e, text);
    } else return say({ error: "This is not a text box." });
    e.dispatchEvent(new InputEvent("input", { bubbles: true, data: text }));
    e.dispatchEvent(new Event("change", { bubbles: true }));
    if (arg.enter) setTimeout(() => {
      const key = { key: "Enter", code: "Enter", keyCode: 13, which: 13, bubbles: true, cancelable: true };
      const go = e.dispatchEvent(new KeyboardEvent("keydown", key));
      e.dispatchEvent(new KeyboardEvent("keyup", key));
      if (go && e.form) { e.form.removeAttribute("target"); e.form.requestSubmit(); }
    }, 0);
    return say({});
  }
  return say({ error: "unknown" });
})()
