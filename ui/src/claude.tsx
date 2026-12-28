import { useEffect, useRef, useState } from "preact/hooks";
import { act, byId, call, overview, page, toast } from "./state";
import { pickFolder } from "./chat";
import { Sign } from "./brands";
import { Working } from "./doing";
import { Button, copy } from "./ui";
import type { ClaudeStatus } from "./types";

/** Claude Code on the Connectors page: one button that does whatever is still missing. */
export function ClaudeCode() {
  const [s, setS] = useState<ClaudeStatus | null>(null);
  const [cmd, setCmd] = useState("");
  const [step, setStep] = useState<"" | "install" | "add" | "remove">("");
  const [err, setErr] = useState("");
  const here = useRef(true);
  const o = overview.value!;
  const coder = byId(o.inUse.coder);
  const look = async () => {
    const now = await call<ClaudeStatus>("claude_status").catch(() => null);
    if (here.current && now) setS(now);
    return now;
  };
  useEffect(() => {
    here.current = true;
    const again = () => void look();
    again();
    void call<string>("claude_command").then(setCmd, () => {});
    addEventListener("focus", again);
    return () => {
      here.current = false;
      removeEventListener("focus", again);
    };
  }, [o.settings.gatewayPort, o.settings.gatewayToken, o.settings.claudeContext]);

  const connect = async () => {
    let now = await look();
    if (!now?.canAdd) {
      setStep("install");
      if ((await act("claude_install")) === undefined && !(await look())?.installed) return setStep("");
      // The installer runs in its own window, so watch for the result.
      for (let n = 0; n < 200 && here.current && !now?.canAdd; n++) {
        await new Promise((r) => setTimeout(r, 3000));
        now = await look();
      }
      if (!here.current) return;
      if (!now?.canAdd) {
        setStep("");
        return toast("Claude Code is not installed yet. Press Connect again when its installer is done.", true);
      }
    }
    setStep("add");
    setErr("");
    try {
      await call("claude_tools", { add: true });
      toast("Connected and tested. If Claude Code is open, start it again.");
    } catch (e) {
      setErr(String(e));
    }
    await look();
    setStep("");
  };
  const remove = async () => {
    setStep("remove");
    if ((await act("claude_tools", { add: false })) !== undefined) toast("Disconnected.");
    await look();
    setStep("");
  };
  const launch = async () => {
    const folder = await pickFolder();
    if (folder) await act("claude_launch", { folder });
  };
  const about = step === "install" ? "Its installer is open in another window. This connects by itself when that is done."
    : s?.toolsStale ? "This belongs to another copy of Lumus. Press Connect to use this one."
    : !s || s.canAdd ? "Claude makes pictures, clips, speech and game sounds on this PC and saves them in your project. It opens Lumus by itself when it needs it."
    : "Not on this PC yet. Connect opens Anthropic's own installer first, then connects.";

  const report = s ? [`Lumus ${o.version}`, `Claude Code: ${s.path ?? "not found"}${s.path ? `, ${s.version ? `version ${s.version}` : "does not answer"}` : ""}`,
    `Connected: ${s.toolsAdded ? "yes" : s.toolsStale ? "to another copy of Lumus" : "no"}`, `Port: ${o.settings.gatewayPort}${o.gatewayError ? `, ${o.gatewayError}` : ""}`, ...(err ? [`Problem: ${err}`] : [])].join("\n") : "";

  return (
    <section>
      <h2>Claude Code</h2>
      {o.gatewayError && <div class="err">{o.gatewayError}</div>}
      <div class="line signed">
        <Sign id="claudecode" name="Claude Code" />
        <div>
          <b>Use your models in Claude Code</b>{s?.toolsAdded && <span class="have-it">On</span>}
          <p>{about}</p>
        </div>
        <div class="line-act">
          {s?.toolsAdded ? <Button small kind="quiet" disabled={!!step} onClick={() => void remove()}>Disconnect</Button>
            : <Button small kind="primary" disabled={!s || !!step} onClick={() => void connect()}>{step && <Working doing="connect" size={16} />}{step === "install" ? "Waiting for the installer" : step ? "Connecting" : "Connect"}</Button>}
        </div>
      </div>
      <div class="line">
        <div>
          <b>Run Claude Code on your own models</b>
          <p>Opens it in a folder you pick, with {coder?.name ?? "your coding model"} doing the thinking. Free, no account, and your normal setup stays as it is. The first answer can take a few minutes.</p>
        </div>
        <div class="line-act">
          {coder ? s && !s.installed ? <Button small onClick={() => void act("claude_install")}>Install Claude Code</Button> : <Button small disabled={!s} onClick={() => void launch()}>Choose a folder</Button> : <Button small onClick={() => (page.value = "models")}>Get a coding model</Button>}
        </div>
      </div>
      {err && <div class="err" role="alert">{err}</div>}
      {s && (
        <details class="own-terminal">
          <summary>It does not work</summary>
          <p class="hint">Close every Claude Code window, start it again and type /mcp there. Lumus has to be in the list. If it is not, press {s.toolsAdded ? "Test" : "Connect"} and send these lines along when you ask for help.</p>
          <div class="cmd"><pre class="selectable">{report}</pre><Button small icon="copy" onClick={() => void copy(report)}>Copy</Button></div>
          {s.toolsAdded && <Button small disabled={!!step} onClick={() => void connect()}>{step ? "Testing" : "Test"}</Button>}
        </details>
      )}
      {s?.installed && coder && (
        <details class="own-terminal">
          <summary>Start it from your own terminal</summary>
          <p class="hint">Paste this into PowerShell in your project folder. It contains your private key, so do not share it.</p>
          <div class="cmd"><pre class="selectable">{cmd}</pre><Button small icon="copy" onClick={() => void copy(cmd)}>Copy</Button></div>
        </details>
      )}
    </section>
  );
}
