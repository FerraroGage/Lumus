import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import { act, filesTick, call } from "./state";
import { base, size } from "./format";
import { highlight, langOf } from "./markdown";
import { Icon } from "./icons";
import { Button, Choice, IconButton } from "./ui";

interface Entry { path: string; size: number }

export function ProjectPanel({ path, working }: { path: string; working: boolean }) {
  const [files, setFiles] = useState<Entry[] | null>(null);
  const [tab, setTab] = useState<"preview" | "files">("files");
  const [sel, setSel] = useState<string | null>(null);
  const [body, setBody] = useState("");
  const [url, setUrl] = useState("");
  const [nonce, setNonce] = useState(0);
  const [errors, setErrors] = useState<string[]>([]);
  const frame = useRef<HTMLIFrameElement>(null);
  const tick = filesTick.value;
  const pages = useMemo(() => (files ?? []).filter((f) => /\.html?$/i.test(f.path)).sort((a, b) => Number(!/(^|\/)index\.html$/i.test(a.path)) - Number(!/(^|\/)index\.html$/i.test(b.path)) || a.path.length - b.path.length), [files]);
  const pageFile = pages[0]?.path;
  const seen = useRef(false);

  useEffect(() => { setSel(null); setErrors([]); setFiles(null); seen.current = false; setTab("files"); }, [path]);
  useEffect(() => {
    let on = true;
    call<Entry[]>("project_files", { path }).then((f) => on && setFiles(f), () => on && setFiles([]));
    return () => { on = false; };
  }, [path, tick]);
  useEffect(() => {
    if (!sel) return;
    let on = true;
    call<string>("read_file", { project: path, path: sel }).then((t) => on && setBody(t), (e) => on && setBody(String(e)));
    return () => { on = false; };
  }, [path, sel, tick]);
  // Wait for the turn to end: a half-written game only shows errors.
  useEffect(() => {
    if (!pageFile || working) return;
    if (!seen.current) { seen.current = true; setTab("preview"); }
    void act<string>("preview", { project: path }).then((u) => { if (u) { setUrl(u + pageFile.split("/").map(encodeURIComponent).join("/")); setErrors([]); setNonce((n) => n + 1); } });
  }, [pageFile, path, working, tick]);
  useEffect(() => {
    const f = (e: MessageEvent) => {
      if (e.source !== frame.current?.contentWindow || e.data?.luminaire !== "error") return;
      setErrors((x) => (x.includes(e.data.text) || x.length > 4 ? x : [...x, String(e.data.text)]));
    };
    addEventListener("message", f);
    return () => removeEventListener("message", f);
  }, []);

  return (
    <aside class="panel" aria-label="Project">
      <header class="bar">
        <Choice label="Project view" value={tab} onChange={setTab} options={[{ value: "preview", label: "Preview" }, { value: "files", label: `Files${files?.length ? ` ${files.length}` : ""}` }]} />
        <span class="grow" />
        {tab === "preview" && url && <IconButton icon="retry" label="Reload" onClick={() => { setErrors([]); setNonce(nonce + 1); }} />}
        {tab === "preview" && url && <IconButton icon="open" label="Open in browser" onClick={() => void act("open_link", { url })} />}
        <IconButton icon="folder" label="Show folder" onClick={() => void act("show_path", { path })} />
      </header>
      {tab === "preview" ? (
        url ? (
          <div class="preview">
            <iframe key={nonce} ref={frame} src={url} title="Preview" sandbox="allow-scripts allow-same-origin allow-pointer-lock allow-forms allow-modals" onLoad={() => frame.current?.contentWindow?.focus()} />
            {errors.length > 0 && !working && (
              <div class="page-err">
                <Icon name="warn" size={16} />
                <span class="selectable">{errors[0]}{errors.length > 1 && `, and ${errors.length - 1} more`}</span>
                <Button small onClick={() => dispatchEvent(new CustomEvent("pl-draft", { detail: `The page reports these errors. Find the cause and fix it:\n${errors.join("\n")}` }))}>Ask to fix</Button>
              </div>
            )}
          </div>
        ) : <p class="none">{working ? "The preview opens when the work is done." : "There is no web page in this folder to show."}</p>
      ) : sel ? (
        <div class="reader">
          <button type="button" class="back" onClick={() => setSel(null)}><Icon name="chevron" size={14} />{sel}</button>
          <pre class="selectable"><code dangerouslySetInnerHTML={{ __html: highlight(body, langOf(sel)) }} /></pre>
        </div>
      ) : (
        <ul class="tree">
          {files?.map((f) => (
            <li><button type="button" onClick={() => { setBody(""); setSel(f.path); }}><Icon name="file" size={14} /><span>{f.path}</span><small>{size(f.size)}</small></button></li>
          ))}
          {files?.length === 0 && <p class="none">{base(path)} is empty so far.</p>}
        </ul>
      )}
    </aside>
  );
}
