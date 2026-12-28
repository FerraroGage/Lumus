import { useEffect, useRef, useState } from "preact/hooks";
import { act, call, overview, refresh, toast } from "./state";
import { Working } from "./doing";
import { COMMAND, KAGGLE, NOTEBOOK, RULES } from "./notebook";
import { Sign } from "./brands";
import { Button, Dialog } from "./ui";

type Place = "colab" | "kaggle" | "own";

function LinkDialog({ onDone }: { onDone: () => void }) {
  const [place, setPlace] = useState<Place>("colab");
  const [link, setLink] = useState("");
  const [wait, setWait] = useState(false);
  const [err, setErr] = useState("");
  const [opened, setOpened] = useState(false);
  const tried = useRef("");
  const open = (url: string) => void act("open_link", { url });
  const go = async (link: string) => {
    tried.current = link;
    setLink(link);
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
  // The link is copied in the browser. Lumus looks for it, connects and comes back to the front,
  // so nobody has to switch windows.
  const look = async (first = false) => {
    const t = await call<string | null>("remote_copied").catch(() => null);
    if (!t || t === tried.current) return;
    // One that was there before may be old.
    if (first) tried.current = t;
    else {
      void act("come_back");
      void go(t);
    }
  };
  const busy = useRef(false);
  busy.current = wait;
  useEffect(() => {
    void look(true);
    const t = setInterval(() => { if (!busy.current) void look(); }, 1200);
    return () => clearInterval(t);
  }, []);
  const copy = () => navigator.clipboard.writeText(COMMAND).then(() => toast("Copied."), () => toast("Select the line and copy it."));
  return (
    <Dialog title="Borrow a GPU" onClose={onDone}>
      <form class="form" onSubmit={(e) => { e.preventDefault(); void go(link); }}>
        <div class="places" role="radiogroup" aria-label="Where">
          {([["colab", "Google Colab", "Free with a Google account"], ["kaggle", "Kaggle", "Free, about 30 hours a week"], ["own", "Another computer", "Yours or a rented one"]] as [Place, string, string][]).map(([id, name, note]) => (
            <button type="button" role="radio" aria-checked={place === id} class={place === id ? "on" : ""} onClick={() => { setPlace(id); setOpened(false); }}><Sign id={id} name={name} /><b>{name}</b><small>{note}</small></button>
          ))}
        </div>
        {place === "own" ? (
          <>
            <p>Run this in a terminal on any Linux computer with an NVIDIA card. Then copy the link it shows.</p>
            <pre class="command">{COMMAND}</pre>
            <div class="acts"><Button kind="primary" onClick={() => { void copy(); setOpened(true); }}>Copy the command</Button></div>
          </>
        ) : (
          <>
            <ol class="steps-text">
              <li>Open the page{place === "colab" ? " and sign in with Google" : ", sign in, and pick GPU T4 x2 and Internet under Settings there. Kaggle asks for your phone number once"}.</li>
              <li>Press the play button there. The first start takes a few minutes.</li>
              <li>Press Copy the link there. Lumus does the rest.</li>
            </ol>
            <div class="acts"><Button kind="primary" disabled={wait} onClick={() => { open(place === "colab" ? NOTEBOOK : KAGGLE); setOpened(true); }}>{opened ? "Open it again" : place === "colab" ? "Open Google Colab" : "Open Kaggle"}</Button></div>
          </>
        )}
        {(opened || wait) && <p class="waits" role="status"><Working doing={wait ? "connect" : "wait"} size={18} />{wait ? "Connecting to the graphics card" : "Waiting for the link. You can leave this open."}</p>}
        <label>Or paste the link<input autocomplete="off" value={link} placeholder="lumus://connect?..." onInput={(e) => setLink(e.currentTarget.value)} /></label>
        {err && <div class="err" role="alert">{err}</div>}
        <div class="acts"><Button type="submit" disabled={wait || !link.trim()}>{wait && <Working doing="connect" size={16} />}{wait ? "Connecting" : "Connect"}</Button></div>
        <p class="hint">It stops after 30 minutes without a question, to save your free hours. What you type goes to that computer through a Cloudflare tunnel. {place === "colab" && <>Google limits using Colab from other apps like this, above all on its free plan, and can stop it or restrict your account. <button type="button" class="link" onClick={() => open(RULES)}>Read Colab's rules</button> first.</>}{place === "kaggle" && <>Kaggle gives a limited number of free hours each week. <button type="button" class="link" onClick={() => open("https://www.kaggle.com/terms")}>Read Kaggle's terms</button> first.</>}</p>
      </form>
    </Dialog>
  );
}

/** A graphics card on another computer that does the text work. */
export function RemoteGpu() {
  const [open, setOpen] = useState(false);
  const r = overview.value!.remote;
  const [ending, setEnding] = useState(false);
  const end = async () => {
    setEnding(true);
    if ((await act("remote_stop")) !== undefined) toast("The GPU is off. Models on this PC answer again.");
    await refresh();
    setEnding(false);
  };
  const stop = async () => {
    if ((await act("remote_disconnect")) !== undefined) toast("Disconnected. Models on this PC answer again.");
    await refresh();
  };
  return (
    <section>
      <h2>Borrowed graphics card</h2>
      <div class="line signed">
        <Sign id={r ? "own" : "colab"} name="GPU" />
        <div>
          <b>{r ? r.model : "Google Colab, Kaggle or another computer"}</b>{r?.up && <span class="have-it">On</span>}
          <p>{!r ? "Chat and code with a bigger model than your PC can run, for free. Pictures, videos and speech stay on this PC."
            : r.up ? `Chat and coding run on ${r.gpu ?? "another computer"}. What you type goes there.${r.idle ? ` It stops after ${r.idle} minutes without a question.` : ""}`
            : <span class="warn">It does not answer. If its notebook has ended, start it again and connect with the new link. Models on this PC answer until then.</span>}</p>
        </div>
        <div class="line-act">
          {(!r || !r.up) && <Button small kind={r ? "primary" : undefined} onClick={() => setOpen(true)}>{r ? "New link" : "Connect"}</Button>}
          {r?.up && <Button small disabled={ending} onClick={() => void end()}>Stop GPU</Button>}
          {r && <Button small kind="quiet" onClick={() => void stop()}>Disconnect</Button>}
        </div>
      </div>
      {open && <LinkDialog onDone={() => setOpen(false)} />}
    </section>
  );
}
