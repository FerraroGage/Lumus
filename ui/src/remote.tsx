import { useEffect, useRef, useState } from "preact/hooks";
import { act, call, overview, refresh, toast } from "./state";
import { Working } from "./doing";
import { COMMAND, KAGGLE, NOTEBOOK, RULES } from "./notebook";
import { Button, Choice, Dialog } from "./ui";

type Place = "colab" | "kaggle" | "own";

function LinkDialog({ onDone }: { onDone: () => void }) {
  const [place, setPlace] = useState<Place>("colab");
  const [link, setLink] = useState("");
  const [wait, setWait] = useState(false);
  const [err, setErr] = useState("");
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
  // The link was copied in the browser, so it is there when this window is looked at again.
  const look = async (first = false) => {
    const t = await call<string | null>("remote_copied").catch(() => null);
    if (!t || t === tried.current) return;
    // One that was there before may be old.
    if (first) tried.current = t;
    else void go(t);
  };
  useEffect(() => {
    void look(true);
    const back = () => void look();
    window.addEventListener("focus", back);
    return () => window.removeEventListener("focus", back);
  }, []);
  const copy = () => navigator.clipboard.writeText(COMMAND).then(() => toast("Copied."), () => toast("Select the line and copy it."));
  return (
    <Dialog title="Borrow a GPU" onClose={onDone}>
      <form class="form" onSubmit={(e) => { e.preventDefault(); void go(link); }}>
        <Choice label="Where" value={place} onChange={setPlace} options={[{ value: "colab", label: "Google Colab" }, { value: "kaggle", label: "Kaggle" }, { value: "own", label: "Other computer" }]} />
        {place === "own" ? (
          <>
            <p>Run this in a terminal on any Linux computer with an NVIDIA card, your own or a rented one. Then copy the link it shows.</p>
            <pre class="command">{COMMAND}</pre>
            <div class="acts"><Button kind="primary" onClick={() => void copy()}>Copy the command</Button></div>
          </>
        ) : (
          <>
            <ol class="steps-text">
              <li>Open the page and sign in{place === "colab" ? " with Google" : ""}.</li>
              {place === "kaggle" && <li>Under Settings there, choose GPU T4 x2 as accelerator and turn on Internet. Kaggle asks for your phone number once.</li>}
              <li>Press the play button. The first start takes a few minutes.</li>
              <li>Press Copy the link and come back. Lumus connects by itself.</li>
            </ol>
            <div class="acts"><Button kind="primary" disabled={wait} onClick={() => open(place === "colab" ? NOTEBOOK : KAGGLE)}>{place === "colab" ? "Open Google Colab" : "Open Kaggle"}</Button></div>
          </>
        )}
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
      <h2>Remote GPU</h2>
      <div class="line">
        <div>
          <b>{r ? r.model : "Borrow a graphics card"}</b>{r?.up && <span class="have-it">On</span>}
          <p>{!r ? "Chat and code with a model that runs on Google Colab or another computer. Pictures, videos and speech stay on this PC."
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
