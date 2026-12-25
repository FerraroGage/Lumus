"""Uses the installed app the way Claude Code does: starts `lumus.exe --mcp` and talks to it."""
import json, os, queue, subprocess, sys, tempfile, threading

p = subprocess.Popen([sys.argv[1], "--mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
answers = queue.Queue()
threading.Thread(target=lambda: [answers.put(json.loads(l)) for l in p.stdout], daemon=True).start()


def ask(method, **params):
    q = {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}
    p.stdin.write((json.dumps(q) + "\n").encode())
    p.stdin.flush()
    return answers.get(timeout=90)["result"]


assert ask("initialize", protocolVersion="2025-06-18")["serverInfo"]["name"] == "lumus"
assert len(ask("tools/list")["tools"]) == 9
to = os.path.join(tempfile.mkdtemp(), "sounds", "coin.wav")
r = ask("tools/call", name="make_game_sound", arguments={"kind": "coin", "save_to": to})
print(r["content"][-1]["text"])
assert not r.get("isError") and os.path.getsize(to) > 1000
p.stdin.close()
p.wait(10)
