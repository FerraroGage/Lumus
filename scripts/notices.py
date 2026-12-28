"""Collects the licence texts of everything that ships inside the app into one file."""
import hashlib, json, pathlib, subprocess, sys

root = pathlib.Path(__file__).resolve().parent.parent
seen, out = {}, []

def add(name, licence, folder):
    texts = [p.read_text("utf-8", "replace").strip() for p in sorted(folder.glob("*"))
             if p.is_file() and p.name.lower().startswith(("licen", "copying", "notice", "ofl"))]
    for t in texts or [f"Licensed under {licence}."]:
        key = hashlib.sha256(t.encode()).hexdigest()
        if key in seen:
            seen[key][0].append(name)
        else:
            seen[key] = ([name], t)
            out.append(key)

for manifest in ["Cargo.toml", "installer/Cargo.toml"]:
    meta = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--manifest-path", str(root / manifest), "--filter-platform", "x86_64-pc-windows-msvc"]))
    for p in meta["packages"]:
        if p["source"]:
            add(f'{p["name"]} {p["version"]}', p["license"], pathlib.Path(p["manifest_path"]).parent)

for pkg in ["preact", "@preact/signals", "@preact/signals-core", "marked", "dompurify", "highlight.js", "@tauri-apps/api",
            "@tauri-apps/plugin-dialog", "simple-icons", "@fontsource-variable/source-serif-4", "@fontsource-variable/hanken-grotesk", "@fontsource/jetbrains-mono"]:
    d = root / "ui/node_modules" / pkg
    j = json.loads((d / "package.json").read_text())
    add(f'{pkg} {j["version"]}', j.get("license"), d)

with open(sys.argv[1], "w", encoding="utf-8") as f:
    f.write("Lumus contains the following software.\n")
    for key in out:
        names, text = seen[key]
        f.write(f"\n{'=' * 78}\n{', '.join(dict.fromkeys(names))}\n{'-' * 78}\n{text}\n")
