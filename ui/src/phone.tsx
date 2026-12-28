import { useState } from "preact/hooks";
import { act, overview, refresh, saveSettings, toast } from "./state";
import { Sign } from "./brands";
import { Working } from "./doing";
import { Button, confirm, copy, Dialog, Switch } from "./ui";

const APP = "https://github.com/FerraroGage/lumus/releases";
const ago = (ms: number) => { const m = Math.floor((Date.now() - ms) / 60_000); return m < 2 ? "just now" : m < 60 ? `${m} minutes ago` : m < 1440 ? `${Math.floor(m / 60)} hours ago` : `${Math.floor(m / 1440)} days ago`; };

/** The phone app, with the models of this PC behind it. */
export function PhoneApp() {
  const o = overview.value!;
  const p = o.phone;
  const [show, setShow] = useState(false);
  const set = (v: Partial<{ on: boolean; away: boolean }>) => saveSettings({ phone: { ...o.settings.phone, ...v } });
  const begin = async () => { if (!p.on) await set({ on: true }); setShow(true); };
  return (
    <section>
      <h2>Your phone</h2>
      <div class="line signed">
        <Sign id="phone" name="Phone" />
        <div>
          <b>Lumus on your phone</b>{p.on && <span class="have-it">On</span>}
          <p>{!p.on ? "Chat from the phone app with the models on this PC. Scan one code and it stays connected." : p.seen ? `${p.name || "Your phone"} was here ${ago(p.seen)}.` : "Scan the code with the phone app to connect it."}</p>
          {p.trouble && <p class="warn">{p.trouble}</p>}
        </div>
        <div class="line-act">
          <Button small kind={p.on ? undefined : "primary"} onClick={() => void begin()}>{p.on ? "Show the code" : "Connect a phone"}</Button>
          {p.on && <Button small kind="quiet" onClick={() => void set({ on: false })}>Turn off</Button>}
        </div>
      </div>
      {p.on && (
        <div class="line">
          <div><b>Also away from home</b><p>{!p.away ? "Off. The phone connects when both are in the same network, straight to this PC." : p.open ? "On. Away from home the phone comes through a free Cloudflare tunnel. This PC has to be on, with Lumus open." : "Opening the tunnel. The first time downloads a small program from Cloudflare."}</p></div>
          <div class="line-act">{p.away && !p.open && !p.trouble && <Working doing="connect" size={18} />}<Switch label="Also away from home" on={p.away} onChange={(away) => away ? confirm("Connect from anywhere?", "Your phone then reaches this PC over the internet, through a free tunnel of Cloudflare. The way there is encrypted, and only a phone with your code gets in. Cloudflare runs the tunnel, so it could technically see what passes through. Lumus also leaves an encrypted note with the current address on ntfy.sh, so the phone finds the way after a restart.", "Turn on", () => void set({ away })) : void set({ away })} /></div>
        </div>
      )}
      {show && (
        <Dialog title="Connect your phone" onClose={() => setShow(false)}>
          <div class="scan">
            {p.code ? <div class="code-pic" role="img" aria-label="Code to scan with the phone app" dangerouslySetInnerHTML={{ __html: p.code }} /> : <div class="code-pic waits"><Working doing="connect" size={28} /></div>}
            <ol class="steps-text">
              <li>Open Lumus on your phone. <button type="button" class="link" onClick={() => void act("open_link", { url: APP })}>Get the app</button></li>
              <li>Tap Scan the code, and point it here.</li>
            </ol>
            <p class="hint">Both need to be in the same Wi-Fi for the first time{p.away ? ", or wait until the tunnel is open" : ""}. Windows may ask once whether Lumus may use your network: choose Allow. Anyone with this code can use your models, so do not share it.</p>
            <div class="acts">
              <Button small icon="copy" disabled={!p.link} onClick={() => void copy(p.link!, "Copied. Open it on your phone.")}>Copy as a link</Button>
              <Button small kind="quiet" onClick={() => confirm("Make a new code?", "Phones that are connected now have to scan the new one.", "Make new code", async () => { await act("new_phone_key"); await refresh(); toast("This is the new code."); })}>New code</Button>
            </div>
          </div>
        </Dialog>
      )}
    </section>
  );
}
