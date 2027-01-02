"""Check the two locked Cargo graphs and optionally inspect stripped Apple builds."""

import argparse
import json
from pathlib import Path
import re
import subprocess
import tomllib

PEERS = Path(__file__).resolve().parents[1]
ROOT = PEERS.parent
VARIANTS = ("default", "next")
ASSETS = (
    PEERS / "crates/weavon-brotli/src/dictionary.bin",
    PEERS / "proof/src/forms.tsv",
    PEERS / "proof/src/decompositions.txt",
    PEERS / "proof/src/clusters.tsv",
    PEERS / "proof/src/ink.tsv",
    PEERS / "proof/src/mirrors.tsv",
    PEERS / "proof/src/lookalikes.txt",
    PEERS / "proof/src/font/cids.tsv",
    PEERS / "proof/src/font/dingbats.tsv",
    PEERS / "proof/src/font/expansions.txt",
    PEERS / "proof/src/font/glyphs.tsv",
    PEERS / "proof/src/font/names.txt",
    PEERS / "web-reflow/fonts/DejaVuSans.ttf",
    *sorted(PEERS.glob("crates/weavon-font-subset/src/unicode/*.bin")),
    *sorted(PEERS.glob("crates/weavon-script-shaper/src/unicode/*.bin")),
)
MARKERS = (b"pdf.glyph-v1", b"pdf.glyphs", b"invoice.validate", b"pdf.brotli.decode",
           b"closure_sha256", b"E_FOR_UPSTREAM_MISMATCH", b"EN16931-1.3.17", b"ZUGFeRD-2.6")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def output(*command):
    return subprocess.check_output(command, cwd=ROOT, text=True)


def metadata(root):
    data = json.loads(output("cargo", "metadata", "--locked", "--offline", "--all-features",
                             "--format-version", "1", "--manifest-path", root / "Cargo.toml"))
    require(Path(data["workspace_root"]) == root, "unexpected workspace")
    packages = data["packages"]
    nodes = data["resolve"]["nodes"]
    print(root.name, "members", len(data["workspace_members"]), "packages", len(packages),
          "resolved edges", sum(len(node["deps"]) for node in nodes))
    return packages, set(data["workspace_members"])


def identities(packages, name):
    return {p["id"] for p in packages if p["name"] == name}


def graphs():
    root, _ = metadata(ROOT)
    peers, members = metadata(PEERS)
    workspace = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]
    version = workspace["package"]["version"]
    core_series = version.split(".", 2)[:2]
    excluded = {p["name"] for p in peers if p["id"] in members}
    require(len(excluded) == len(members), "duplicate companion identity")
    for p in peers:
        if p["id"] in members:
            require(p["publish"] == [], p["name"] + " can be published")
            if p["version"].split(".", 2)[:2] == core_series:
                require(p["version"] == version, f"{p['name']} is at {p['version']}, expected {version}")
        if p["name"].startswith("weavon-"):
            ids = identities(root + peers, p["name"])
            require(len(ids) == 1, f"multiple identities {ids}")
    for name in ("weavon-base", "weavon-opc-kernel", "weavon-alloc", "weavon-companion-ipc"):
        require(identities(root, name) == identities(peers, name) != set(), name)
    if identities(root, "weavon-xlsx-adapter"):
        require(identities(root, "weavon-xlsx-adapter") == identities(peers, "weavon-xlsx-adapter"),
                "weavon-xlsx-adapter")
    for package in root:
        require(not Path(package["manifest_path"]).is_relative_to(PEERS), package["name"])
        for dep in package["dependencies"]:
            if dep.get("path"):
                require(not Path(dep["path"]).resolve().is_relative_to(PEERS), dep)
            require(dep["name"] not in excluded, dep)
    require("companions" in workspace["exclude"], "missing workspace exclusion")
    for dep in workspace.get("dependencies", {}).values():
        if isinstance(dep, dict) and "path" in dep:
            require(not (ROOT / dep["path"]).resolve().is_relative_to(PEERS), dep)
    print("root declarations", sum(len(p["dependencies"]) for p in root),
          "edges into companions 0, shared identities unique")
    for variant in VARIANTS:
        for target, edges in (("all", "all"), ("aarch64-apple-darwin", "normal,no-proc-macro")):
            features = ["--features", variant] if variant != "default" else []
            tree = output("cargo", "tree", "--locked", "--offline", "-p", "weavon-cli",
                          "--target", target, "--edges", edges, "--prefix", "none", *features)
            names = {line.split()[0] for line in tree.splitlines() if line.strip()}
            require("weavon-cli" in names and not names & excluded and str(PEERS) not in tree,
                    f"invalid {variant} tree {names & excluded}")
            print(variant, target, edges, "tree lines", len(tree.splitlines()), "companion hits 0")
    return excluded


def inspect(program, link_map, excluded):
    subprocess.run(["codesign", "--verify", "--strict", program], check=True)
    require("arm64" in output("file", program), "expected arm64")
    sections = output("otool", "-l", program)
    require("sectname __text" in sections and "sectname __const" in sections, "missing sections")
    symbols = output("nm", "-a", program)
    linked = link_map.read_text()
    require("__text" in linked and "__const" in linked, "incomplete linker map")
    forbidden = re.compile("|".join(re.escape(n).replace(r"\-", "[-_]") for n in sorted(excluded)))
    raw_forbidden = re.compile(
        "|".join(
            r"weavon(?:_book|-book(?!\.html))" if n == "weavon-book" else re.escape(n).replace(r"\-", "[-_]")
            for n in sorted(excluded)
        )
    )
    data = program.read_bytes()
    for text, pattern in ((symbols, forbidden), (linked, forbidden), (data.decode("latin-1"), raw_forbidden)):
        hit = pattern.search(text)
        require(not hit and "/companions/" not in text, f"companion in {program.name} {hit}")
    blocks = 0
    for path in ASSETS:
        asset = path.read_bytes()
        require(len(asset) > 512, path)
        for start in {*range(0, len(asset) - 255, 256), len(asset) - 256}:
            block = asset[start:start + 256]
            if len(set(block)) == 1:
                continue
            require(block not in data, f"{path.name} at {start}")
            blocks += 1
    for marker in MARKERS:
        require(marker not in data, marker)
    print(program.name, len(data), "bytes, symbols", len(symbols.splitlines()),
          "map lines", len(linked.splitlines()), "asset blocks", blocks,
          "markers", len(MARKERS), "companion hits 0")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for feature in VARIANTS:
        parser.add_argument("--" + feature, nargs=2, type=Path, metavar=("PROGRAM", "MAP"))
    args = parser.parse_args()
    names = graphs()
    for pair in (args.default, args.next):
        if pair:
            inspect(*pair, names)
