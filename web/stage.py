"""Build and measure a self-contained editor distribution."""

import argparse
import base64
import gzip
import hashlib
import json
import shutil
from pathlib import Path

WEB = Path(__file__).resolve().parent
MODULE = WEB.parent / "crates/weavon-wasm/js/weavon.mjs"
FONT = "instrument-sans-latin.woff2"
BUNDLE = "weavon.local.js"
CSP = ("default-src 'none'; worker-src 'self'; script-src 'self' 'wasm-unsafe-eval'; "
       "connect-src 'none'; style-src 'self'; img-src 'self'; font-src 'self'; "
       "base-uri 'none'; form-action 'none'; frame-ancestors 'none'")
SERVER_CSP = ("default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; "
              "img-src 'self' blob: data:; object-src 'none'; base-uri 'none'; "
              "frame-ancestors 'none'")
OFFLINE_CSP = "default-src 'none'; script-src 'self'; connect-src 'self'"
LIMITS = {"wasm": 3799999, "ui": 57000, "font": 30000, "total": 3886999}


def ledger(dest: Path) -> dict:
    sizes = {"wasm": 0, "ui": 0, "font": 0}
    for path in sorted(dest.rglob("*")):
        if path.is_file():
            category = {FONT: "font", BUNDLE: "wasm"}.get(path.name, "ui")
            sizes[category] += len(gzip.compress(path.read_bytes(), compresslevel=9, mtime=0))
    return {**sizes, "total": sum(sizes.values())}


def stage(wasm: Path, dest: Path) -> None:
    payload = base64.b64encode(gzip.compress(wasm.read_bytes(), compresslevel=9, mtime=0)).decode("ascii")
    wrapper = MODULE.read_text(encoding="utf-8").replace("\nexport ", "\n").replace("import.meta.url", "location.href")
    dest.mkdir(parents=True, exist_ok=True)
    for name in ("app.js", "motion.js", "bridge.js", "styles.css", "weavon-mark.svg",
                 "weave-field-light.svg", FONT, "editor.css", "editor.js", "frame.js", "worker.js"):
        shutil.copyfile(WEB / name, dest / name)
    shutil.copyfile(WEB.parent / "third_party/licences/instrument-sans-ofl.txt", dest / "instrument-sans-ofl.txt")
    shutil.copyfile(WEB / "private.html", dest / "index.html")
    (dest / BUNDLE).write_text(
        '"use strict";\nglobalThis.loadWeavon = async () => {\n' + wrapper
        + f'\nconst packed = "{payload}";\n'
        + """function unpack(encoded) {
  if (Uint8Array.fromBase64) return Uint8Array.fromBase64(encoded);
  const raw = atob(encoded);
  const bytes = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
  return bytes;
}
const bytes = unpack(packed);
const stream = new Blob([bytes]).stream().pipeThrough(new DecompressionStream("gzip"));
const compiled = await WebAssembly.compile(await new Response(stream).arrayBuffer());
return new WeavonWasm(await Runtime.load(compiled), compiled);
};
""", encoding="utf-8")
    html = (WEB / "index.html").read_text(encoding="utf-8")
    (dest / "server.html").write_text(html.replace('<script defer src="app.js">',
        '<script defer src="weavon.local.js"></script>\n  <script defer src="app.js">'), encoding="utf-8")
    policy = (
        "/*\n"
        f"  Content-Security-Policy: {CSP}\n"
        "  X-Content-Type-Options: nosniff\n"
        "  Referrer-Policy: no-referrer\n"
        "/server.html\n"
        "  ! Content-Security-Policy\n"
        f"  Content-Security-Policy: {SERVER_CSP}\n"
        "/server\n"
        "  ! Content-Security-Policy\n"
        f"  Content-Security-Policy: {SERVER_CSP}\n"
        "/offline.js\n"
        "  ! Content-Security-Policy\n"
        f"  Content-Security-Policy: {OFFLINE_CSP}\n"
        "  Cache-Control: public, max-age=3600\n"
    )
    (dest / "_headers").write_text(policy, encoding="utf-8")
    build = hashlib.sha256()
    for path in sorted(dest.iterdir()):
        if path.is_file() and path.name != "offline.js":
            build.update(path.read_bytes())
    service = (WEB / "offline.js").read_text(encoding="utf-8")
    (dest / "offline.js").write_text(service.replace("BUILD", json.dumps(build.hexdigest())), encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("wasm", type=Path)
    parser.add_argument("dest", type=Path)
    args = parser.parse_args()
    stage(args.wasm, args.dest)
    sizes = ledger(args.dest)
    print(json.dumps(sizes))
    for key, limit in LIMITS.items():
        if sizes[key] > limit:
            parser.error(f"{key} exceeds {limit} bytes")
