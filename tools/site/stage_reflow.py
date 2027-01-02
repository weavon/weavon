#!/usr/bin/env python3
"""Build the PDF reflow engine and put it into the site with its samples.

    stage_reflow.py [--offline]   build companions/web-reflow for WebAssembly and
                                  write site/wasm/reflow.wasm and site/samples/
    stage_reflow.py --check       check the files that an earlier run wrote

Git ignores the staged files. The Pages workflow writes them before it uploads
the site. For a local preview, run this script and serve the site folder:

    python3 -B tools/site/stage_reflow.py
    python3 -m http.server --directory site
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MODULE = "site/wasm/reflow.wasm"
SAMPLES = {f"site/samples/{name}.pdf": f"companions/web-reflow/samples/{name}.pdf" for name in ("agreement", "paper", "resume")}
TARGET = "wasm32-unknown-unknown"
# At this level, one edit takes a quarter of the time that it takes at level "z".
RELEASE = {"OPT_LEVEL": "s", "LTO": "fat", "CODEGEN_UNITS": "1", "STRIP": "symbols", "PANIC": "abort"}
IMPORT_SECTION = 2


def output(*command: str) -> str:
    return subprocess.run(command, cwd=ROOT, check=True, capture_output=True, text=True).stdout


def build_paths() -> dict[str, str]:
    """The folders of this machine, with the name that the module gets in their place."""
    commit = next(line.split()[1] for line in output("rustc", "-vV").splitlines() if line.startswith("commit-hash:"))
    sources = Path(output("rustc", "--print", "sysroot").strip()) / "lib/rustlib/src/rust"
    return {str(ROOT): "/weavon", str(sources): f"/rustc/{commit}"}


def build(offline: bool) -> bytes:
    env = {**os.environ, **{f"CARGO_PROFILE_RELEASE_{name}": value for name, value in RELEASE.items()}}
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(f"--remap-path-prefix={path}={name}" for path, name in build_paths().items())
    command = [
        "cargo", "build", "--manifest-path", "companions/Cargo.toml", "-p", "weavon-web-reflow",
        "--target", TARGET, "--release", "--locked", "--message-format", "json-render-diagnostics",
    ]
    done = subprocess.run(command + ["--offline"] * offline, cwd=ROOT, env=env, check=True, stdout=subprocess.PIPE, text=True)
    artifacts = (json.loads(line) for line in done.stdout.splitlines())
    return next(Path(a["executable"]).read_bytes() for a in artifacts if a.get("executable"))


def number(data: bytes, at: int) -> tuple[int, int]:
    """Read one LEB128 number and the offset after it."""
    value = shift = 0
    while True:
        byte = data[at]
        value |= (byte & 0x7F) << shift
        at, shift = at + 1, shift + 7
        if byte < 0x80:
            return value, at


def import_count(data: bytes) -> int:
    at = 8
    while at < len(data):
        section = data[at]
        size, at = number(data, at + 1)
        if section == IMPORT_SECTION:
            return number(data, at)[0]
        at += size
    return 0


def problems(data: bytes) -> list[str]:
    """The reasons why a module must not go to the site."""
    if data[:8] != b"\x00asm\x01\x00\x00\x00":
        return ["it is not a WebAssembly module"]
    found = []
    if count := import_count(data):
        found.append(f"it has {count} imports, but the page gives it none")
    found += [f"it holds the path {path}" for path in {str(ROOT), str(Path.home())} if path.encode() in data]
    return found


def write(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as part:
        part.write(data)
    os.chmod(part.name, 0o644)
    os.replace(part.name, path)


def check(root: Path) -> list[str]:
    missing = [name for name in (MODULE, *SAMPLES) if not (root / name).is_file()]
    if missing:
        return [f"{name} is missing (run tools/site/stage_reflow.py)" for name in missing]
    found = [f"{MODULE}: {reason}" for reason in problems((root / MODULE).read_bytes())]
    found += [
        f"{name} differs from {source}"
        for name, source in SAMPLES.items()
        if (root / name).read_bytes() != (root / source).read_bytes()
    ]
    return found


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--offline", action="store_true", help="build without the network")
    parser.add_argument("--check", action="store_true", help="check the staged files and build nothing")
    parser.add_argument("--root", type=Path, default=ROOT, help="the checkout that --check reads")
    args = parser.parse_args()
    if not args.check:
        data = build(args.offline)
        if found := problems(data):
            print("\n".join(f"reflow.wasm: {reason}" for reason in found), file=sys.stderr)
            return 1
        write(ROOT / MODULE, data)
        for name, source in SAMPLES.items():
            write(ROOT / name, (ROOT / source).read_bytes())
    found = check(args.root)
    print("\n".join(found) if found else f"{MODULE}: {(args.root / MODULE).stat().st_size:,} bytes, 0 imports")
    return bool(found)


if __name__ == "__main__":
    raise SystemExit(main())
