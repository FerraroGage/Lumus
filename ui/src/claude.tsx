import { useEffect, useRef, useState } from "preact/hooks";
import { act, byId, call, overview, page, toast } from "./state";
import { pickFolder } from "./chat";
import { Working } from "./doing";
import { Button, copy } from "./ui";
import type { ClaudeStatus } from "./types";

/** Claude Code on the Connectors page: one button that does whatever is still missing. */
export function ClaudeCode() {
  const [s, setS] = useState<ClaudeStatus | null>(null);
  const [cmd, setCmd] = useState("");
  const [step, setStep] = useState<"" | "install" | "add" | "remove">("");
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
    if (!now?.installed) {
      setStep("install");
      if ((await act("claude_install")) === undefined && !(await look())?.installed) return setStep("");
      // The installer runs in its own window, so watch for the result.
      for (let n = 0; n < 200 && here.current && !now?.installed; n++) {
        await new Promise((r) => setTimeout(r, 3000));
        now = await look();
      }
      if (!here.current) return;
      if (!now?.installed) {
        setStep("");
        return toast("Claude Code is not installed yet. Press Connect again when its installer is done.", true);
      }
    }
    setStep("add");
    if ((await act("claude_tools", { add: true })) !== undefined) toast("Connected. If Claude Code is open, start it again.");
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
    : s?.toolsStale ? "The address or key has changed. Press Connect to fix it."
    : !s || s.installed ? "Lets Claude Code draw pictures, make clips, speak and hand jobs to the models on this PC while Lumus is open."
    : "Not on this PC yet. Connect opens Anthropic's own installer first, then connects.";

  return (
    <section>
      <h2>Claude Code</h2>
      {o.gatewayError && <div class="err">{o.gatewayError}</div>}
      <div class="line">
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
          {coder ? <Button small disabled={!s?.installed} onClick={() => void launch()}>Choose a folder</Button> : <Button small onClick={() => (page.value = "models")}>Get a coding model</Button>}
        </div>
      </div>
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
