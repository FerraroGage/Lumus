"""Runs a chat model on this machine's graphics card and lets your own Lumus apps use it.

It starts llama.cpp, puts a small server with a private key in front of it, and opens a
Cloudflare quick tunnel to that server. Quick tunnels hold back streamed answers and cut
long silences, so the apps collect an answer in pieces instead of keeping one long request.

    python3 lumus_remote.py

It picks a model that fits the card, or takes the one you name with --model. After half an
hour without a question it stops, so a borrowed card does not use up its hours for nothing.

Needs Linux, Python 3.9 or newer and nothing else.
"""
import argparse, codecs, hmac, html, http.client, json, os, re, secrets, shutil, socket, subprocess, sys
import tarfile, threading, time, urllib.error, urllib.parse, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

HERE = os.path.join(os.path.expanduser("~"), "lumus-remote")
PATHS = {"/v1/chat/completions", "/v1/messages", "/v1/messages/count_tokens"}
MOST_BODY = 64 << 20
MOST_JOBS = 16
# A phone stops asking while its screen is off, so an answer carries on for a while.
FORGOTTEN = 300
KEPT = 1800
# From how much graphics memory on, in GB: name, model, picture reader. The first that fits is used.
FITS = [
    (22, "Qwen3.8 27B", "unsloth/Qwen3.8-27B-GGUF/Qwen3.8-27B-UD-Q4_K_M.gguf", "unsloth/Qwen3.8-27B-GGUF/mmproj-F16.gguf"),
    (10, "Qwen3.5 9B", "unsloth/Qwen3.5-9B-GGUF/Qwen3.5-9B-Q4_K_M.gguf", "unsloth/Qwen3.5-9B-GGUF/mmproj-F16.gguf"),
    (0, "Qwen3.5 4B", "unsloth/Qwen3.5-4B-GGUF/Qwen3.5-4B-Q4_K_M.gguf", "unsloth/Qwen3.5-4B-GGUF/mmproj-F16.gguf"),
]


def say(*a):
    print(*a, flush=True)


# ---- answers ----

class Job:
    """One request to the model. Its answer is kept until it was collected or grows old."""

    def __init__(self, upstream, key, path, body):
        self.changed = threading.Condition()
        self.text, self.done, self.status, self.kind = "", False, None, None
        self.asked = time.time()
        self.stopped = False
        self.conn = http.client.HTTPConnection("127.0.0.1", upstream, timeout=3600)
        threading.Thread(target=self._run, args=(key, path, body), daemon=True).start()

    def _run(self, key, path, body):
        try:
            self.conn.request("POST", path, body, {"Content-Type": "application/json", "Authorization": "Bearer " + key})
            r = self.conn.getresponse()
            with self.changed:
                self.status, self.kind = r.status, r.getheader("Content-Type", "application/json")
                self.changed.notify_all()
            # A character can be cut in half between two pieces.
            words = codecs.getincrementaldecoder("utf-8")("replace")
            while True:
                b = r.read1(65536)
                self._add(words.decode(b, final=not b))
                if not b:
                    break
        except Exception as e:
            if not self.stopped:
                say("The model did not answer:", e)
            with self.changed:
                if self.status is None:
                    self.status, self.kind = 502, "application/json"
                    self.text = json.dumps({"error": {"type": "api_error", "message": "The model on the remote computer stopped. Start the notebook again."}})
                elif not self.stopped and "event-stream" in (self.kind or ""):
                    self.text += 'data: {"error":{"message":"The model on the remote computer stopped."}}\n\n'
        finally:
            self.conn.close()
            with self.changed:
                self.done = True
                self.changed.notify_all()

    def _add(self, t):
        if t:
            with self.changed:
                self.text += t
                self.changed.notify_all()

    def collect(self, at, wait):
        end = time.time() + wait
        with self.changed:
            self.asked = time.time()
            while len(self.text) <= at and not self.done and time.time() < end:
                self.changed.wait(max(0.01, end - time.time()))
            if not self.done and len(self.text) > at:
                # Words come one by one; a short pause sends several together.
                self.changed.wait_for(lambda: self.done, 0.12)
            self.asked = time.time()
            return {"status": self.status, "type": self.kind, "text": self.text[at:], "at": len(self.text), "done": self.done}

    def stop(self):
        self.stopped = True
        s = self.conn.sock
        if s:
            try:
                s.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass


class Desk:
    def __init__(self, upstream, upstream_key, info):
        self.upstream, self.upstream_key, self.info = upstream, upstream_key, info
        self.jobs, self.lock = {}, threading.Lock()
        self.used, self.stop = time.time(), threading.Event()

    def start(self, id, path, body):
        """Starting the same id twice is one job, so an app can safely try again."""
        self.tidy()
        self.used = time.time()
        with self.lock:
            if id in self.jobs:
                return True
            if sum(not j.done for j in self.jobs.values()) >= MOST_JOBS:
                return False
            self.jobs[id] = Job(self.upstream, self.upstream_key, path, body)
            return True

    def tidy(self):
        now = time.time()
        with self.lock:
            for id, j in list(self.jobs.items()):
                idle = now - j.asked
                if not j.done and idle > FORGOTTEN:
                    j.stop()
                elif j.done and idle > KEPT:
                    del self.jobs[id]

    def idle(self):
        """Seconds since the last question was asked or answered."""
        with self.lock:
            if any(not j.done for j in self.jobs.values()):
                self.used = time.time()
        return time.time() - self.used

    def find(self, id):
        with self.lock:
            return self.jobs.get(id)

    def drop(self, id):
        with self.lock:
            j = self.jobs.pop(id, None)
        if j:
            j.stop()


def serve(desk, key, port=0):
    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        timeout = 120

        def log_message(self, *a):
            pass

        def answer(self, code, v=None):
            b = b"" if v is None else json.dumps(v).encode()
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(b)))
            self.send_header("Cache-Control", "no-store")
            # The phone app is a page of its own. The key, not the address of the page, decides.
            self.send_header("Access-Control-Allow-Origin", "*")
            self.end_headers()
            self.wfile.write(b)

        def allowed(self):
            got = self.headers.get("Authorization", "").encode()
            if hmac.compare_digest(got, ("Bearer " + key).encode()):
                return True
            self.close_connection = True
            self.answer(401, {"error": {"message": "Wrong key. Copy the newest link from the notebook."}})
            return False

        def job(self):
            m = re.fullmatch(r"/lumus/jobs/([0-9a-zA-Z-]{8,64})", self.path.split("?")[0])
            return m and m.group(1)

        def do_OPTIONS(self):
            self.send_response(204)
            self.send_header("Access-Control-Allow-Origin", "*")
            self.send_header("Access-Control-Allow-Headers", "authorization, content-type")
            self.send_header("Access-Control-Allow-Methods", "GET, POST, DELETE")
            self.send_header("Access-Control-Max-Age", "7200")
            self.send_header("Content-Length", "0")
            self.end_headers()

        def do_GET(self):
            if not self.allowed():
                return
            if self.path == "/lumus/info":
                return self.answer(200, desk.info)
            j = self.job() and desk.find(self.job())
            if not j:
                return self.answer(404, {"error": {"message": "This answer is no longer here."}})
            q = urllib.parse.parse_qs(urllib.parse.urlsplit(self.path).query)
            num = lambda k, d: int(q[k][0]) if k in q and q[k][0].isdigit() else d
            self.answer(200, j.collect(num("at", 0), min(num("wait", 20), 25)))

        def do_POST(self):
            if not self.allowed():
                return
            if self.path == "/lumus/stop":
                self.close_connection = True
                self.answer(200, {})
                return desk.stop.set()
            size = self.headers.get("Content-Length", "")
            if not size.isdigit() or int(size) > MOST_BODY:
                self.close_connection = True
                return self.answer(413, {"error": {"message": "This request is too big."}})
            raw = self.rfile.read(int(size))
            try:
                q = json.loads(raw)
                path, body = q["path"], json.dumps(q["body"]).encode()
            except (ValueError, KeyError, TypeError):
                return self.answer(400, {"error": {"message": "The request is not valid."}})
            if not self.job() or path not in PATHS:
                return self.answer(404, {"error": {"message": "There is nothing at this address."}})
            if not desk.start(self.job(), path, body):
                return self.answer(429, {"error": {"message": "Too many questions at once. Try again in a moment."}})
            self.answer(200, {"id": self.job()})

        def do_DELETE(self):
            if self.allowed():
                if self.job():
                    desk.drop(self.job())
                self.answer(200, {})

    class Server(ThreadingHTTPServer):
        daemon_threads = True

        def handle_error(self, *a):
            # Somebody hung up. Real faults inside an answer are reported where they happen.
            pass

    s = Server(("127.0.0.1", port), Handler)
    threading.Thread(target=s.serve_forever, daemon=True).start()
    return s


# ---- getting ready ----

def fetch(url, to, what):
    """Downloads to a file, carrying on where an earlier try stopped."""
    if os.path.exists(to):
        return to
    os.makedirs(os.path.dirname(to), exist_ok=True)
    part, tries = to + ".part", 0
    while True:
        have = os.path.getsize(part) if os.path.exists(part) else 0
        req = urllib.request.Request(url, headers={"User-Agent": "lumus-remote", **({"Range": f"bytes={have}-"} if have else {})})
        try:
            with urllib.request.urlopen(req, timeout=60) as r:
                if have and r.status != 206:
                    have = 0
                total = have + int(r.headers.get("Content-Length") or 0)
                with open(part, "ab" if have else "wb") as f:
                    shown = time.time()
                    while b := r.read(4 << 20):
                        f.write(b)
                        have += len(b)
                        if time.time() - shown > 5:
                            shown = time.time()
                            say(f"  {what}: {have / 1e9:.1f} of {total / 1e9:.1f} GB")
            if total and have < total:
                raise OSError("the connection was cut")
            os.replace(part, to)
            return to
        except urllib.error.HTTPError as e:
            if e.code == 416 and have:
                os.replace(part, to)
                return to
            if e.code in (401, 403, 404):
                sys.exit(f"{what} could not be downloaded ({e.code}). Check the name. Models that ask you to accept terms do not work here.")
            problem = e
        except OSError as e:
            problem = e
        tries += 1
        if tries > 5:
            sys.exit(f"{what} could not be downloaded: {problem}")
        time.sleep(2 * tries)


def works(exe, want_gpu):
    try:
        o = subprocess.run([exe, "--list-devices"], capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL)
    except (OSError, subprocess.TimeoutExpired):
        return False
    return o.returncode == 0 and (not want_gpu or "CUDA0" in o.stdout + o.stderr)


def newest():
    """Tag and files of the newest llama.cpp release that has builds for this machine."""
    req = urllib.request.Request("https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=8", headers={"User-Agent": "lumus-remote"})
    with urllib.request.urlopen(req, timeout=30) as r:
        for rel in json.load(r):
            files = {a["name"]: a["browser_download_url"] for a in rel["assets"]}
            main = sorted(n for n in files if re.fullmatch(r"llama-.*-bin-ubuntu-cuda-[\d.]+-x64\.tar\.gz", n))
            if main:
                # The oldest CUDA version runs on the widest range of drivers.
                return [(n, files[n]) for n in (main[0], "cudart-" + main[0]) if n in files]
    raise OSError("no build found")


def engine():
    """llama.cpp from its own releases, or built here when those do not run on this system."""
    top = os.path.join(HERE, "engine")
    find = lambda: next((os.path.join(d, "llama-server") for d, _, f in os.walk(top) if "llama-server" in f), None)
    if find() and works(find(), True):
        return find()
    shutil.rmtree(top, ignore_errors=True)
    say("Getting llama.cpp")
    try:
        for name, url in newest():
            f = fetch(url, os.path.join(HERE, name), "llama.cpp")
            with tarfile.open(f) as t:
                t.extractall(top, filter="data")
            os.remove(f)
        exe = find()
        # The CUDA libraries belong beside the program.
        for d, _, files in os.walk(top):
            for n in files:
                if n.startswith("lib") and exe and d != os.path.dirname(exe):
                    shutil.move(os.path.join(d, n), os.path.join(os.path.dirname(exe), n))
        if exe and works(exe, True):
            return exe
        say("The ready-made version does not run here, so it is built now. This takes 10 to 20 minutes, once.")
    except (OSError, ValueError, tarfile.TarError) as e:
        say(f"No ready-made version ({e}), so it is built now. This takes 10 to 20 minutes, once.")
    shutil.rmtree(top, ignore_errors=True)
    src = os.path.join(HERE, "source")
    shutil.rmtree(src, ignore_errors=True)
    run = lambda *c: subprocess.run(c, check=True, stdout=subprocess.DEVNULL)
    try:
        run("git", "clone", "-q", "--depth", "1", "https://github.com/ggml-org/llama.cpp", src)
        run("cmake", "-S", src, "-B", top, "-DGGML_CUDA=ON", "-DCMAKE_BUILD_TYPE=Release", "-DLLAMA_BUILD_TESTS=OFF", "-DLLAMA_BUILD_EXAMPLES=OFF")
        run("cmake", "--build", top, "--target", "llama-server", "-j", str(os.cpu_count() or 2))
    except (OSError, subprocess.CalledProcessError) as e:
        sys.exit(f"llama.cpp could not be built: {e}")
    if find() and works(find(), True):
        return find()
    sys.exit("llama.cpp does not find the graphics card.")


def card():
    """Name of the graphics card and the memory of all cards together, in GB."""
    try:
        o = subprocess.run(["nvidia-smi", "--query-gpu=name,memory.total", "--format=csv,noheader,nounits"], capture_output=True, text=True, timeout=30)
        rows = [l.rsplit(",", 1) for l in o.stdout.strip().splitlines() if "," in l]
        if o.returncode or not rows:
            return None, 0
        return rows[0][0].strip(), sum(int(m) for _, m in rows if m.strip().isdigit()) / 1024
    except (OSError, subprocess.TimeoutExpired):
        return None, 0


def pick(memory):
    return next(f[1:] for f in FITS if memory >= f[0])


def give_back():
    """Ends the session at Colab, so its graphics card is free again."""
    if "google.colab" in sys.modules:
        try:
            from google.colab import runtime
            say("Giving the graphics card back to Colab.")
            runtime.unassign()
        except Exception as e:
            say(f"Close this session yourself, under Runtime, Disconnect and delete runtime ({e}).")
    elif os.environ.get("KAGGLE_KERNEL_RUN_TYPE"):
        say("Press Stop session in Kaggle too. Until then it goes on counting your hours.")


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def follow(p, tail):
    for l in p.stdout:
        tail.append(l.rstrip())
        del tail[:-60]


def start_model(exe, model, vision, context, cpu):
    port, key, tail = free_port(), secrets.token_hex(24), []
    cmd = [exe, "-m", model, "--host", "127.0.0.1", "--port", str(port), "-c", str(context), "-np", "1", "--jinja", "--no-webui"]
    cmd += ["--mmproj", vision] if vision else []
    cmd += ["-ngl", "0"] if cpu else []
    p = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace",
                         env={**os.environ, "LLAMA_API_KEY": key})
    threading.Thread(target=follow, args=(p, tail), daemon=True).start()
    say("Loading the model")
    end = time.time() + 900
    while time.time() < end:
        if p.poll() is not None:
            sys.exit("The model could not be loaded. The last lines of llama.cpp:\n" + "\n".join(tail[-15:]))
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/health", timeout=3) as r:
                if r.status == 200:
                    return p, port, key
        except OSError:
            pass
        time.sleep(0.5)
    p.kill()
    sys.exit("The model took longer than 15 minutes to load.")


def open_tunnel(port):
    exe = shutil.which("cloudflared") or os.path.join(HERE, "cloudflared")
    if not os.path.exists(exe):
        fetch("https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-amd64", exe, "Cloudflare tunnel")
        os.chmod(exe, 0o755)
    p = subprocess.Popen([exe, "tunnel", "--no-autoupdate", "--url", f"http://127.0.0.1:{port}"], stdin=subprocess.DEVNULL,
                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
    tail, end = [], time.time() + 60
    threading.Thread(target=follow, args=(p, tail), daemon=True).start()
    while time.time() < end and p.poll() is None:
        m = re.search(r"https://(?!api\.)[a-z0-9-]+\.trycloudflare\.com", "\n".join(tail))
        if m:
            return p, m.group(0)
        time.sleep(0.3)
    p.kill()
    sys.exit("The tunnel could not be opened. Run this again in a minute.\n" + "\n".join(tail[-8:]))


def link(url, key):
    return "lumus://connect?" + urllib.parse.urlencode({"url": url, "key": key})


# A notebook may forbid the newer way to copy, so the old one goes first.
COPY = ("const t=document.createElement('textarea');t.value=this.dataset.l;document.body.append(t);t.select();"
        "let ok=document.execCommand('copy');t.remove();"
        "const done=()=>this.textContent='Copied. Now go back to Lumus.';"
        "ok?done():navigator.clipboard.writeText(this.dataset.l).then(done,()=>this.textContent='Copy the line above instead')")


def show(l, info):
    say("\n" + "=" * 60 + f"\n{info['model']} is ready on {info['gpu'] or 'the processor'}.\n\nYour private link, for Lumus on your PC and your phone:\n\n{l}\n")
    say("Anyone with this link can use this machine. It stops working when this stops.\n" + "=" * 60)
    if "google.colab" in sys.modules or "ipykernel" in sys.modules:
        try:
            from IPython.display import HTML, display
            display(HTML(f'<button data-l="{html.escape(l)}" style="font-size:16px;padding:10px 18px" onclick="{COPY}">Copy the link</button>'))
            subprocess.run([sys.executable, "-m", "pip", "install", "-q", "segno"], check=True)
            import segno
            say("Or scan this with your phone's camera:")
            display(HTML(segno.make(l).svg_inline(scale=5, border=3, light="white")))
        except Exception:
            pass


def main(argv=None):
    a = argparse.ArgumentParser()
    a.add_argument("--model", default="", help="owner/repository/file.gguf on Hugging Face, or a file on this machine. Without it, one that fits is picked")
    a.add_argument("--vision", default="", help="the file that lets it see pictures, in the same way")
    a.add_argument("--name", default="")
    a.add_argument("--context", type=int, default=32768)
    a.add_argument("--idle", type=float, default=30, help="stop after this many minutes without a question, 0 for never")
    a.add_argument("--cpu", action="store_true", help="run without a graphics card")
    a.add_argument("--engine", help="path of an existing llama-server")
    a.add_argument("--no-tunnel", action="store_true", help="only reachable from this machine")
    a = a.parse_args(argv)

    gpu, memory = card()
    if not gpu and not a.cpu:
        sys.exit("This machine has no graphics card turned on. In Colab, open Runtime, Change runtime type, choose T4 GPU, save, and run this again. In Kaggle, choose GPU T4 x2 under Settings, Accelerator.")
    if not a.model:
        a.name, a.model, a.vision = pick(memory)
        say(f"{a.name} fits this machine.")

    def get(m, what):
        if not m or os.path.isfile(m):
            return m
        bits = m.strip().removeprefix("https://huggingface.co/").replace("/resolve/main/", "/").replace("/blob/main/", "/").split("/")
        if len(bits) < 3 or ".." in bits or not bits[-1].lower().endswith(".gguf"):
            sys.exit(f"{m} is not a model. Write it as owner/repository/file.gguf")
        url = "https://huggingface.co/" + "/".join(bits[:2]) + "/resolve/main/" + urllib.parse.quote("/".join(bits[2:]))
        return fetch(url, os.path.join(HERE, "models", *bits), what)

    exe = a.engine or engine()
    say("Getting the model")
    model, vision = get(a.model, "Model"), get(a.vision, "Picture reader")
    name = a.name or os.path.basename(model).rsplit(".", 1)[0]
    p, port, inner = start_model(exe, model, vision, a.context, a.cpu)
    info = {"app": "lumus-remote", "version": 1, "model": name, "context": a.context, "vision": bool(vision), "gpu": gpu, "idle": a.idle}
    key, t, over = secrets.token_hex(32), None, False
    desk = Desk(port, inner, info)
    s = serve(desk, key)
    try:
        url = f"http://127.0.0.1:{s.server_address[1]}"
        if not a.no_tunnel:
            t, url = open_tunnel(s.server_address[1])
        show(link(url, key), info)
        if a.idle:
            say(f"It stops by itself after {a.idle:g} minutes without a question.")
        while p.poll() is None and (t is None or t.poll() is None):
            desk.tidy()
            if desk.stop.wait(min(5, a.idle * 60 or 5)) or (a.idle and desk.idle() > a.idle * 60):
                over = True
                say("Stopped from Lumus." if desk.stop.is_set() else f"Nobody asked anything for {a.idle:g} minutes, so it stopped.", "Run this again for a new link.")
                break
        else:
            say("The model stopped." if p.poll() is not None else "The tunnel closed.", "Run this again for a new link.")
    except KeyboardInterrupt:
        say("Stopped.")
    finally:
        s.shutdown()
        for x in (t, p):
            if x:
                x.kill()
    if over:
        give_back()


if __name__ == "__main__":
    main()
