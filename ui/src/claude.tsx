import { useEffect, useState } from "preact/hooks";
import { act, byId, call, overview, page, toast } from "./state";
import { pickFolder } from "./chat";
import { Button, copy } from "./ui";
import type { ClaudeStatus } from "./types";

export function ClaudePage() {
  const [s, setS] = useState<ClaudeStatus | null>(null);
  const [cmd, setCmd] = useState("");
  const [wait, setWait] = useState(false);
  const o = overview.value!;
  const coder = byId(o.inUse.coder);
  const look = () => {
    void call<ClaudeStatus>("claude_status").then(setS);
    void call<string>("claude_command").then(setCmd);
  };
  useEffect(() => {
    look();
    addEventListener("focus", look);
    return () => removeEventListener("focus", look);
  }, [o.settings.gatewayPort, o.settings.gatewayToken, o.settings.claudeContext]);
  const tools = async (add: boolean) => {
    setWait(true);
    if ((await act("claude_tools", { add })) !== undefined) toast(add ? "Added. Restart Claude Code if it is open." : "Removed.");
    setWait(false);
    look();
  };
  const launch = async () => {
    const folder = await pickFolder();
    if (folder) await act("claude_launch", { folder });
  };
  const low = o.settings.claudeContext < 32768;

  return (
    <div class="page claude">
      <header class="page-head">
        <h1>Claude Code</h1>
        <p>{!s ? "Looking for Claude Code" : s.installed ? `Version ${s.version ?? "unknown"} is installed` : s.canAdd ? "Found the Claude desktop app, but not the terminal version" : "Not installed on this PC"}</p>
      </header>
      {o.gatewayError && <div class="err">{o.gatewayError}</div>}
      <section class="way">
        <h2>Give Claude Code your local models</h2>
        <p>Keep using Claude as normal, and let it make pictures, clips, speech and game sounds on this PC and save them in your project. Try asking it to "make a title screen with lumus". It opens Lumus by itself when it needs it.</p>
        <div class="acts">
          {s?.toolsAdded ? <><span class="have-it">Added</span><Button disabled={wait} onClick={() => void tools(false)}>Remove</Button></>
            : <Button kind="primary" disabled={!s?.canAdd || wait} onClick={() => void tools(true)}>{wait ? "Adding" : s?.toolsStale ? "Reconnect" : "Add to Claude Code"}</Button>}
        </div>
        {s?.toolsStale && <p class="hint">This was added by an older version or another copy of Lumus. Reconnect so Claude Code can open Lumus by itself.</p>}
      </section>
      {s && !s.installed && (
        <section class="way">
          <h2>{s.canAdd ? "Get the terminal version" : "Get Claude Code first"}</h2>
          <p>{s.canAdd ? "You only need this to run Claude Code on your own models. " : "Claude Code is Anthropic's coding assistant. "}This opens a window that runs Anthropic's own installer from claude.ai.</p>
          <div class="acts"><Button kind="primary" onClick={() => void act("claude_install")}>Install Claude Code</Button><Button kind="quiet" onClick={look}>Check again</Button></div>
        </section>
      )}
      <section class="way">
        <h2>Run Claude Code on your own models</h2>
        <p>Opens Claude Code in a folder you pick, with {coder ? <b>{coder.name}</b> : "your coding model"} doing the thinking on this PC. It costs nothing and needs no account. Your normal Claude Code setup is not changed.</p>
        <div class="acts">
          <Button kind="primary" disabled={!s?.installed || !coder} onClick={() => void launch()}>Choose a folder and start</Button>
          {!coder && <Button onClick={() => (page.value = "models")}>Get a coding model</Button>}
        </div>
        <p class="hint">Local models are slower and make more mistakes than Claude, and the first answer can take a few minutes. {low && "Raise the Claude Code context in Settings to at least 32,768 or it may run out of room."}</p>
        <details>
          <summary>Start it from your own terminal</summary>
          <p class="hint">Paste this into PowerShell in your project folder. It contains your private key, so do not share it.</p>
          <div class="cmd"><pre class="selectable">{cmd}</pre><Button small icon="copy" onClick={() => void copy(cmd)}>Copy</Button></div>
        </details>
      </section>
      <section class="way">
        <h2>Other programs</h2>
        <p>Anything that works with the OpenAI or Anthropic API can use your models at this address, from this PC only.</p>
        <dl class="addr">
          <dt>OpenAI address</dt><dd class="selectable">http://127.0.0.1:{o.settings.gatewayPort}/v1</dd>
          <dt>Anthropic address</dt><dd class="selectable">http://127.0.0.1:{o.settings.gatewayPort}</dd>
          <dt>Models</dt><dd class="selectable">lumus-code, lumus-chat</dd>
          <dt>Key</dt><dd><Button small icon="copy" onClick={() => void copy(o.settings.gatewayToken, "Key copied.")}>Copy key</Button></dd>
        </dl>
      </section>
    </div>
  );
}
