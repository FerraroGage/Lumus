"""Writes remote/Lumus_GPU.ipynb from remote/lumus_remote.py and the model list.
With --check it only tells whether the notebook is up to date."""
import json, pathlib, sys

top = pathlib.Path(__file__).resolve().parent.parent
code = (top / "remote/lumus_remote.py").read_text(encoding="utf-8")
assert "'''" not in code, "the program goes between these quotes"
catalog = {m["id"]: m for m in json.loads((top / "catalog/catalog.json").read_text(encoding="utf-8"))["models"]}

OFFER = {"qwen3.5-9b": "", "gemma-4-12b": "", "gpt-oss-20b": "", "qwen3.5-4b": "", "qwen3.8-27b": " (needs a card with 24 GB)"}
models = {}
for id, note in OFFER.items():
    m = catalog[id]
    of = lambda kind: next((f"{f['repo']}/{f['path']}" for f in m["files"] if f["kind"] == kind), "")
    models[m["name"] + note] = [of("model"), of("vision")]
AUTO = "Automatic (fits the card)"
# The program picks by itself, from the same files as the app.
known = {tuple(v) for v in models.values()}
space = {}
exec(code.split("# From how much")[1].split("\n", 1)[1].split("\n]\n")[0] + "\n]\n", space)
assert all(f[2:] in known for f in space["FITS"]), "FITS in lumus_remote.py names other files than the catalog"

intro = """# Lumus on a borrowed graphics card

Runs a chat model on this machine's graphics card and gives you a private link for Lumus on your PC and your phone.

1. Press the play button below. If a warning about the author shows up, press **Run anyway**. The first start takes a few minutes.
2. Press **Copy the link** when it appears, and go back to Lumus. It connects by itself.

Leave this page open while you use it. It stops after half an hour without a question, so it does not use up your free hours. You can also press **Stop GPU** in Lumus.

On **Kaggle**, first open **Settings** there, choose **GPU T4 x2** under Accelerator and turn on **Internet**. When you are done, press **Stop session**.

**Before you start.** Google's rules limit using Colab from other apps, above all on the free plan without compute units, and Google can end the session or restrict your account. Please read [the rules](https://research.google.com/colaboratory/faq.html). Sessions also end by themselves, and each start gives a new link. Kaggle has [terms](https://www.kaggle.com/terms) of its own.

What you type passes through Cloudflare to this machine. Anyone who has the link can use the model, so do not share it."""

cell = f"""#@title Start {{ display-mode: "form" }}
MODEL = {json.dumps(AUTO)} #@param {json.dumps([AUTO, *models])}
#@markdown To use another model from Hugging Face, write it as owner/repository/file.gguf
OTHER_MODEL = "" #@param {{type:"string"}}
STOP_AFTER_MINUTES = 30 #@param [15, 30, 60, 120] {{type:"raw"}}
CONTEXT = 32768 #@param [8192, 16384, 32768, 65536] {{type:"raw"}}

MODELS = {json.dumps(models, indent=1)}

CODE = r'''{code}'''

lumus = {{"__name__": "lumus_remote"}}
exec(compile(CODE, "lumus_remote.py", "exec"), lumus)
model, vision = (OTHER_MODEL.strip(), "") if OTHER_MODEL.strip() else MODELS.get(MODEL, ("", ""))
name = "" if not model or OTHER_MODEL.strip() else MODEL.split(" (")[0]
try:
    lumus["main"](["--model", model, "--vision", vision, "--name", name, "--context", str(CONTEXT), "--idle", str(STOP_AFTER_MINUTES)])
except SystemExit as e:
    print(e)
"""

lines = lambda s: s.splitlines(keepends=True)
book = {
    "nbformat": 4, "nbformat_minor": 0,
    "metadata": {"accelerator": "GPU", "colab": {"name": "Lumus_GPU.ipynb", "provenance": [], "gpuType": "T4"},
                 "kaggle": {"accelerator": "nvidiaTeslaT4", "isGpuEnabled": True, "isInternetEnabled": True, "language": "python", "sourceType": "notebook"},
                 "kernelspec": {"name": "python3", "display_name": "Python 3"}, "language_info": {"name": "python"}},
    "cells": [
        {"cell_type": "markdown", "metadata": {}, "source": lines(intro)},
        {"cell_type": "code", "metadata": {"cellView": "form"}, "execution_count": None, "outputs": [], "source": lines(cell)},
    ],
}
out, text = top / "remote/Lumus_GPU.ipynb", json.dumps(book, indent=1, ensure_ascii=False) + "\n"
if "--check" in sys.argv:
    sys.exit(None if out.exists() and out.read_text(encoding="utf-8") == text else "Run scripts/notebook.py, the notebook is out of date.")
out.write_text(text, encoding="utf-8", newline="\n")
