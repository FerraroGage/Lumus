import { useState } from "preact/hooks";
import { act, call, overview, refresh, toast } from "./state";
import { Working } from "./doing";
import { Button, Dialog } from "./ui";

const NOTEBOOK = "https://colab.research.google.com/github/FerraroGage/Lumus/blob/main/remote/Lumus_GPU.ipynb";
const RULES = "https://research.google.com/colaboratory/faq.html";

function LinkDialog({ onDone }: { onDone: () => void }) {
  const [link, setLink] = useState("");
  const [wait, setWait] = useState(false);
  const [err, setErr] = useState("");
  const open = (url: string) => void act("open_link", { url });
  const go = async (e: Event) => {
    e.preventDefault();
    setWait(true);
    setErr("");
    try {
      await call("remote_connect", { link });
      await refresh();
      toast("Connected. Chat and coding run there now.");
      onDone();
    } catch (e) {
      setErr(String(e));
      setWait(false);
    }
  };
  return (
    <Dialog title="Use a remote GPU" onClose={onDone}>
      <form class="form" onSubmit={(e) => void go(e)}>
        <ol class="steps-text">
          <li>Open <button type="button" class="link" onClick={() => open(NOTEBOOK)}>the Lumus notebook</button> in Google Colab and sign in with Google.</li>
          <li>Pick a model and press the play button. The first start takes a few minutes.</li>
          <li>Press Copy the link there, and paste it here.</li>
        </ol>
        <label>Link<input autocomplete="off" value={link} placeholder="lumus://connect?..." onInput={(e) => setLink(e.currentTarget.value)} /></label>
        <p class="hint">What you type then goes to that computer, through a Cloudflare tunnel. Google limits using Colab from other apps like this, above all on its free plan, and can stop it or restrict your account. <button type="button" class="link" onClick={() => open(RULES)}>Read Colab's rules</button> first. The notebook also runs on other Linux computers with an NVIDIA card.</p>
        {err && <div class="err" role="alert">{err}</div>}
        <div class="acts"><Button kind="primary" type="submit" disabled={wait || !link.trim()}>{wait && <Working doing="connect" size={16} />}{wait ? "Connecting" : "Connect"}</Button></div>
      </form>
    </Dialog>
  );
}

/** A graphics card on another computer that does the text work. */
export function RemoteGpu() {
  const [open, setOpen] = useState(false);
  const r = overview.value!.remote;
  const stop = async () => {
    if ((await act("remote_disconnect")) !== undefined) toast("Disconnected. Models on this PC answer again.");
    await refresh();
  };
  return (
    <section>
      <h2>Remote GPU</h2>
      <div class="line">
        <div>
          <b>{r ? r.model : "Borrow a graphics card"}</b>{r?.up && <span class="have-it">On</span>}
          <p>{!r ? "Chat and code with a model that runs on Google Colab or another computer. Pictures, videos and speech stay on this PC."
            : r.up ? `Chat and coding run on ${r.gpu ?? "another computer"}. What you type goes there.`
            : <span class="warn">It does not answer. If its notebook has ended, start it again and connect with the new link. Models on this PC answer until then.</span>}</p>
        </div>
        <div class="line-act">
          {(!r || !r.up) && <Button small kind={r ? "primary" : undefined} onClick={() => setOpen(true)}>{r ? "New link" : "Connect"}</Button>}
          {r && <Button small kind="quiet" onClick={() => void stop()}>Disconnect</Button>}
        </div>
      </div>
      {open && <LinkDialog onDone={() => setOpen(false)} />}
    </section>
  );
}
