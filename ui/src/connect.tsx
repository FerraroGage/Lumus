import { useState } from "preact/hooks";
import { act, call, overview, refresh, saveSettings, toast } from "./state";
import { ClaudeCode } from "./claude";
import { RemoteGpu } from "./remote";
import { Services } from "./services";
import { PhoneApp } from "./phone";
import { Sign } from "./brands";
import { Working } from "./doing";
import { Button, Choice, confirm, Dialog, Switch } from "./ui";
import type { ConnectorKind, ConnectorView } from "./types";

const TOKEN_PAGE: Record<string, string> = { github: "https://github.com/settings/personal-access-tokens/new" };

/** Saves nothing until the service has accepted it. */
function TokenDialog({ c, onDone }: { c: ConnectorView; onDone: () => void }) {
  const [token, setToken] = useState("");
  const [wait, setWait] = useState(false);
  const [err, setErr] = useState("");
  const go = async (e: Event) => {
    e.preventDefault();
    setWait(true);
    setErr("");
    try {
      await call("connect", { id: c.id, token });
      await refresh();
      toast(`${c.name} is connected.`);
      onDone();
    } catch (e) {
      setErr(String(e));
      setWait(false);
    }
  };
  return (
    <Dialog title={`Connect ${c.name}`} onClose={onDone}>
      <form class="form" onSubmit={(e) => void go(e)}>
        {c.id === "github" && (
          <ol class="steps-text">
            <li>Open <button type="button" class="link" onClick={() => void act("open_link", { url: TOKEN_PAGE.github })}>GitHub's token page</button> and sign in.</li>
            <li>Choose which repositories Lumus may use and what it may do there, such as reading and writing issues.</li>
            <li>Press Generate token and paste it here.</li>
          </ol>
        )}
        <label>Token<input type="password" autocomplete="off" value={token} onInput={(e) => setToken(e.currentTarget.value)} /></label>
        <p class="hint">It is stored encrypted for your Windows account and only sent to {c.name}.</p>
        {err && <div class="err" role="alert">{err}</div>}
        <div class="acts"><Button kind="primary" type="submit" disabled={wait || !token.trim()}>{wait && <Working doing="connect" size={16} />}{wait ? "Connecting" : "Connect"}</Button></div>
      </form>
    </Dialog>
  );
}

function AddDialog({ onDone }: { onDone: () => void }) {
  const [name, setName] = useState("");
  const [type, setType] = useState<"http" | "local">("http");
  const [url, setUrl] = useState("");
  const [token, setToken] = useState("");
  const [command, setCommand] = useState("");
  const [args, setArgs] = useState("");
  const [wait, setWait] = useState(false);
  const [err, setErr] = useState("");
  const go = async (e: Event) => {
    e.preventDefault();
    setWait(true);
    setErr("");
    const kind: ConnectorKind = type === "http" ? { type, url: url.trim(), token: !!token.trim() } : { type, command: command.trim(), args: args.split("\n").map((a) => a.trim()).filter(Boolean) };
    let id = "";
    try {
      id = await call<string>("add_connector", { name, kind });
      await call("connect", { id, token: token.trim() || null });
      await refresh();
      toast(`${name} is connected.`);
      onDone();
    } catch (e) {
      if (id) await act("remove_connector", { id });
      setErr(String(e));
      setWait(false);
    }
  };
  return (
    <Dialog title="Add another connector" onClose={onDone}>
      <form class="form" onSubmit={(e) => void go(e)}>
        <p class="hint">Works with any MCP server. Only add ones you trust: a program runs on your PC with your rights, and a service sees what the AI sends it.</p>
        <Choice label="Kind" value={type} onChange={setType} options={[{ value: "http", label: "Web address" }, { value: "local", label: "Program on this PC" }]} />
        <label>Name<input value={name} maxLength={40} onInput={(e) => setName(e.currentTarget.value)} /></label>
        {type === "http" ? (
          <>
            <label>Address<input value={url} placeholder="https://" onInput={(e) => setUrl(e.currentTarget.value)} /></label>
            <label>Token, if it gave you one<input type="password" autocomplete="off" value={token} onInput={(e) => setToken(e.currentTarget.value)} /></label>
          </>
        ) : (
          <>
            <label>Command<input value={command} placeholder="npx" onInput={(e) => setCommand(e.currentTarget.value)} /></label>
            <label>Options, one on each line<textarea rows={3} value={args} onInput={(e) => setArgs(e.currentTarget.value)} /></label>
          </>
        )}
        {err && <div class="err" role="alert">{err}</div>}
        <div class="acts"><Button kind="primary" type="submit" disabled={wait || !name.trim() || !(type === "http" ? url.trim() : command.trim())}>{wait ? "Connecting" : "Connect"}</Button></div>
      </form>
    </Dialog>
  );
}

export function ConnectPage() {
  const o = overview.value!;
  const [token, setToken] = useState<ConnectorView | null>(null);
  const [adding, setAdding] = useState(false);
  const [wait, setWait] = useState("");
  const connect = async (c: ConnectorView) => {
    if (c.kind.type === "http" && c.kind.token) return setToken(c);
    setWait(c.id);
    try {
      await call("connect", { id: c.id, token: null });
      toast(`${c.name} is connected.`);
    } catch (e) {
      toast(String(e), true);
    }
    await refresh();
    setWait("");
  };
  const stop = async (c: ConnectorView) => {
    if (c.own) return confirm(`Remove ${c.name}?`, "Its sign-in is deleted too.", "Remove", async () => { await act("remove_connector", { id: c.id }); await refresh(); });
    await act("disconnect", { id: c.id });
    await refresh();
  };
  return (
    <div class="page connect">
      <header class="page-head">
        <h1>Connectors</h1>
        <p>Everything here is off until you turn it on.</p>
        <span class="grow" />
        <Button icon="plus" onClick={() => setAdding(true)}>Add a connector</Button>
      </header>
      <PhoneApp />
      <Services />
      <RemoteGpu />
      <ClaudeCode />
      <section>
        <h2>For the chat</h2>
        <p class="hint">What it can look up and do for you in a conversation. Just ask, or pick Connector under the message box.</p>
        {o.connectors.map((c) => (
          <div class="line signed" key={c.id}>
            <Sign id={c.id === "browser" ? (o.settings.browser === "firefox" ? "firefox" : "browser") : c.id} name={c.name} />
            <div>
              <b>{c.name}</b>{c.state === "on" && <span class="have-it">On</span>}
              <p>{c.state === "again" ? <span class="warn">It no longer accepts your sign-in.</span> : c.about}{wait === c.id && (c.kind.type === "http" || c.kind.type === "claude") && " If a sign-in opens, finish it there."}</p>
            </div>
            <div class="line-act">
              {c.id === "browser" && c.state === "on" && o.browsers.length > 1 && (
                <select aria-label="Which browser" value={o.settings.browser ?? o.browsers[0].id} onChange={(e) => void saveSettings({ browser: e.currentTarget.value })}>
                  {o.browsers.map((b) => <option value={b.id}>{b.name}</option>)}
                </select>
              )}
              {c.id === "browser" && c.state === "on" && o.settings.unseen && <Button small disabled={!!wait} onClick={async () => { setWait("window"); await act("show_browser"); setWait(""); }}>{wait === "window" ? "Opening" : "Show window"}</Button>}
              {c.state !== "on" && <Button small kind={c.state === "again" ? "primary" : undefined} disabled={!!wait} onClick={() => void connect(c)}>{wait === c.id && <Working doing="connect" size={16} />}{wait === c.id ? "Connecting" : c.state === "again" ? "Sign in again" : "Connect"}</Button>}
              {(c.state !== "off" || c.own) && <Button small kind="quiet" onClick={() => void stop(c)}>{c.own ? "Remove" : "Disconnect"}</Button>}
            </div>
          </div>
        ))}
      </section>
      <section>
        <h2>Out of sight</h2>
        <div class="line">
          <div>
            <b>Work on a hidden desktop</b>
            <p>The browser and the commands of the AI run on a second desktop in the background, so no windows open while you work. Questions still show up in the chat, and Windows itself still asks before a program gets admin rights.</p>
          </div>
          <div class="line-act"><Switch label="Work on a hidden desktop" on={o.settings.unseen} onChange={(unseen) => void saveSettings({ unseen })} /></div>
        </div>
      </section>
      <section>
        <h2>How it stays safe</h2>
        <ul class="points">
          <li>Before it changes, sends or fills in something, Lumus shows you what and asks. Reading in a service from this list does not ask.</li>
          <li>The browser is a separate one with its own sign-ins. Your everyday browser is not touched. Lumus asks before it uses a site for the first time in a chat.</li>
          <li>Each download asks first, with its full address. It goes to your Downloads folder and is never opened by itself.</li>
          <li>It never types passwords, codes or card numbers. You do that yourself: press Show window next to the browser, or wait until the chat shows it.</li>
          <li>What it reads stays on your PC, with the models that run there. Questions to Claude and requests to a service go to them over the internet.</li>
        </ul>
        <p class="hint">Gmail, Google Drive and most other sites work through the web browser: press Show window, sign in there, close it, and ask Lumus to use it.</p>
      </section>
      {token && <TokenDialog c={token} onDone={() => setToken(null)} />}
      {adding && <AddDialog onDone={() => setAdding(false)} />}
    </div>
  );
}
