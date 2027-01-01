#!/usr/bin/env python3
"""Licence scan against a hashed index of copyleft reference text.

A maintainer builds a one-way index once from the copyleft folders:

    licence_scan.py build-index            (reads the copyleft folders)

and runs the scan against that index before a merge:

    licence_scan.py scan [--base REV]      each commit of REV..HEAD that is not on origin/main,
                                           and the files of HEAD against REV and origin/main,
                                           or HEAD alone when HEAD is on origin/main
    licence_scan.py scan --all             the whole tree at HEAD

The index is in $WEAVON_ENV/licence-index. Without WEAVON_ENV, the tool uses
the `env` folder next to the main clone of the repository (the parent folder
of `git rev-parse --git-common-dir`), so it finds the same index from each
linked worktree. REV defaults to the merge base of HEAD and origin/main.

A shingle is a run of 8 words (lower case, split on white space). The index
holds only 8-byte BLAKE2b hashes of shingles, one sorted file for each part,
so it does not hold or reveal the reference text.

The commit scan counts, for each file that a commit adds or changes, the
shingles that the file has and none of the commit's parents had, at the
same path or, for a renamed file, at the path before the rename. So text that
one commit adds and a later commit removes is still found.

A commit hit needs `--min-hits` (default 3) indexed shingles in one commit.
So the default scan also counts, for each file that HEAD changes, the
shingles that the file has at HEAD and does not have at REV or on
origin/main. This finds text that comes in over several commits, each under
the limit. Its hit line names the range `REV..HEAD` in place of a commit.

`scan --all` counts all shingles of each file at HEAD. A hit whose shingles
the same file on origin/main has already is `inherited`: it is listed, but it
does not fail the scan (main's history is audited apart, with the owner).

A row of tools/measure/licence-allow.tsv (path, part, sha256, reason)
allows the hits of one exact file content: the SHA-256 of the file. A change
of the file makes the row stale, so the changed file needs a new review.

Exit codes of `scan`: 0 the scan ran and found no hit to fix; 1 a hit to fix;
2 a tool error, for example a missing, empty or truncated index. A tool error
never gives 0 or 1.

Two more scans need no index, so CI runs them:

    licence_scan.py packs        each pack of font_packs.tsv and the pack of
                                 office_fonts.tsv has a row in the pack table of
                                 docs/DATA_FILES_LICENCES.md with the same
                                 licence, and each licence of that table
                                 and of office_fonts.tsv is on PACK_LICENCES
    licence_scan.py clean-spec   no tracked file starts with the licence header of a
                                 project of docs/PRIOR_ART.md whose code Weavon never
                                 copies, or with a copyleft licence header

`clean-spec` reads the first HEADER_BYTES of each file, because a licence header
is at the start of a file. A row of the allow file with the part `clean-spec`
allows one exact file content. These two scans have the same exit codes.
"""

from __future__ import annotations

import argparse
import bisect
import hashlib
import os
import re
import subprocess
import sys
import traceback
from array import array
from pathlib import Path
from typing import NamedTuple

N = 8
# The suffixes of the CSL data files (styles, locales, their JSON forms).
DATA_SUFFIXES = {".csl", ".xml", ".json"}
MIN_HITS = 3
MAX_BYTES = 5 * 1024 * 1024
SNIFF_BYTES = 8192
ALLOW_FILE = "tools/measure/licence-allow.tsv"


def parts(src: Path, env: Path) -> list[tuple[str, list[Path], set[Path]]]:
    skip = {src / "data" / "templates", src / "data" / "dzslides"}
    out = [
        ("pandoc-manual", [src / "MANUAL.txt"], set()),
        ("pandoc-tests", [src / "test", src / "pandoc-lua-engine" / "test"], set()),
        (
            "pandoc-source",
            [src / "src", src / "doc", src / "pandoc-lua-engine" / "src", src / "pandoc-cli",
             src / "pandoc-server", src / "citeproc", src / "xml-light"],
            set(),
        ),
        ("pandoc-data", [src / "data"], skip),
        ("commonmark-spec", [env / "commonmark-spec"], set()),
        (
            "csl-data",
            [env / "research" / "csl-locales", env / "research" / "citeproc" / "citeproc-0.14.1.1" / "locales",
             env / "tmp" / "citeproc" / "locales", env / "tmp" / "citeproc" / "styles"],
            set(),
        ),
    ]
    marshal = [
        Path(root) / f
        for root, _dirs, files in os.walk(env / "research")
        if "pandoc-lua-marshal" in root
        for f in files
        if f in ("Walk.hs", "SpliceList.hs", "Topdown.hs")
    ]
    if marshal:
        out.append(("pandoc-lua-marshal-gpl", marshal, set()))
    return out


def files_under(roots: list[Path], skip: set[Path]):
    for root in roots:
        if root.is_file():
            yield root
            continue
        for base, dirs, names in os.walk(root):
            dirs[:] = sorted(d for d in dirs if Path(base, d) not in skip and d != ".git")
            for name in sorted(names):
                if not name.startswith("._"):
                    yield Path(base, name)


def decode(raw: bytes | None) -> str | None:
    if raw is None or len(raw) > MAX_BYTES or b"\0" in raw[:SNIFF_BYTES]:
        return None
    return raw.decode("utf-8", errors="replace")


def shingle_hashes(text: str) -> set[int]:
    words = text.lower().split()
    out = set()
    for i in range(len(words) - N + 1):
        digest = hashlib.blake2b("\x1f".join(words[i : i + N]).encode(), digest_size=8).digest()
        out.add(int.from_bytes(digest, "big"))
    return out


def write_index(folder: Path, name: str, hashes: set[int]) -> int:
    folder.mkdir(parents=True, exist_ok=True)
    values = array("Q", sorted(hashes))
    tmp = folder / f"{name}.bin.new"
    with open(tmp, "wb") as handle:
        values.tofile(handle)
    tmp.replace(folder / f"{name}.bin")
    return len(values)


def build_index(src: Path, folder: Path, env: Path) -> None:
    for name, roots, skip in parts(src, env):
        hashes: set[int] = set()
        count = 0
        for path in files_under(roots, skip):
            # The CSL folders also hold tool scripts; only the CSL data counts.
            if name == "csl-data" and path.suffix not in DATA_SUFFIXES:
                continue
            text = decode(path.read_bytes())
            if text is not None:
                hashes |= shingle_hashes(text)
                count += 1
        print(f"{name}: {count} files, {write_index(folder, name, hashes)} shingles")


class ToolError(Exception):
    pass


def env_dir(root: Path | None = None) -> Path:
    """Returns `WEAVON_ENV`, or the `env` folder next to the main clone."""
    if os.environ.get("WEAVON_ENV"):
        return Path(os.environ["WEAVON_ENV"])
    common = subprocess.run(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"], cwd=root,
                            capture_output=True, text=True).stdout.strip()
    if not common:
        raise ToolError("not in a Git clone; set WEAVON_ENV to the folder that holds licence-index")
    return Path(common).parent.parent / "env"


def load_index(folder: Path) -> dict[str, array]:
    out = {}
    for path in sorted(folder.glob("*.bin")):
        if path.name.startswith("._"):
            continue
        data = path.read_bytes()
        if not data or len(data) % 8:
            raise ToolError(f"the index part {path} is empty or truncated; a maintainer must run build-index")
        out[path.stem] = array("Q", data)
    if not out:
        raise ToolError(f"no index in {folder}; set WEAVON_ENV to the folder that holds licence-index, "
                        "or a maintainer must run build-index")
    return out


def contains(values: array, item: int) -> bool:
    i = bisect.bisect_left(values, item)
    return i < len(values) and values[i] == item


def git(*args: str) -> str:
    return subprocess.run(["git", *args], capture_output=True, text=True, check=True).stdout


def show(commit: str, path: str) -> str:
    return subprocess.run(["git", "show", f"{commit}:{path}"], capture_output=True, text=True).stdout


def rev(name: str) -> str | None:
    out = subprocess.run(["git", "rev-parse", "-q", "--verify", f"{name}^{{commit}}"],
                         capture_output=True, text=True).stdout.strip()
    return out or None


class Blobs:
    """File contents at a commit, through one `git cat-file --batch` process."""

    def __init__(self) -> None:
        self.process = subprocess.Popen(["git", "cat-file", "--batch"], stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE)

    def get(self, commit: str | None, path: str) -> bytes | None:
        if commit is None or "\n" in path:
            return None
        self.process.stdin.write(f"{commit}:{path}\n".encode())
        self.process.stdin.flush()
        header = self.process.stdout.readline().split()
        if len(header) != 3 or header[1] != b"blob":
            return None
        data = self.process.stdout.read(int(header[2]) + 1)
        return data[:-1]

    def close(self) -> None:
        self.process.stdin.close()
        self.process.wait()


def allowed(text: str) -> set[tuple[str, str, str]]:
    """The (path, part, sha256) triples of the allow list rows that give a reason."""
    rows = [l.split("\t") for l in text.splitlines() if l.strip() and not l.startswith("#")]
    return {(r[0], r[1], r[2]) for r in rows[1:] if len(r) >= 4 and r[3].strip()}


def part_hits(hashes: set[int], index: dict[str, array]) -> dict[str, set[int]]:
    return {part: {h for h in hashes if contains(values, h)} for part, values in index.items()}


def changed_files(*trees: str) -> list[tuple[str, str]]:
    """(path, source path) of each file that the diff of `trees` adds, changes or renames.

    A renamed file has the path that it had before the rename as its source.
    Other files are their own source.
    """
    fields = git("diff-tree", "-r", "-z", "--no-commit-id", "--find-renames", "-l0",
                 "--name-status", "--diff-filter=AMR", *trees).split("\0")
    out, i = [], 0
    while i + 1 < len(fields):
        if fields[i].startswith("R"):
            out.append((fields[i + 2], fields[i + 1]))
            i += 3
        else:
            out.append((fields[i + 1], fields[i + 1]))
            i += 2
    return out


class Hit(NamedTuple):
    label: str
    path: str
    part: str
    shingles: int
    sha256: str


def added_hits(blobs: Blobs, label: str, sha: str, parents: list[str], index: dict[str, array],
               allow: set[tuple[str, str, str]], min_hits: int) -> list[Hit]:
    """Each file and part where `sha` has at least `min_hits` indexed shingles that `parents` do not have."""
    sources: dict[str, set[tuple[str, str]]] = {}
    for parent in parents or [None]:
        trees = [parent, sha] if parent else ["--root", sha]
        for name, source in changed_files(*trees):
            sources.setdefault(name, set())
            if parent and source != name:
                sources[name].add((parent, source))
    found = []
    for name in sorted(sources):
        if Path(name).name.startswith("._"):
            continue
        raw = blobs.get(sha, name)
        text = decode(raw)
        if text is None:
            continue
        mine = shingle_hashes(text)
        for parent, path in {(p, name) for p in parents} | sources[name]:
            mine -= shingle_hashes(decode(blobs.get(parent, path)) or "")
        digest = hashlib.sha256(raw).hexdigest()
        for part, hits in part_hits(mine, index).items():
            if len(hits) >= min_hits and (name, part, digest) not in allow:
                found.append(Hit(label, name, part, len(hits), digest))
    return found


def commit_hits(blobs: Blobs, commits: list[str], index: dict[str, array], allow: set[tuple[str, str, str]],
                min_hits: int = MIN_HITS) -> list[Hit]:
    return [hit for sha in commits
            for hit in added_hits(blobs, sha[:12], sha, git("rev-list", "--parents", "-n", "1", sha).split()[1:],
                                  index, allow, min_hits)]


def range_hits(blobs: Blobs, base: str, main: str, index: dict[str, array], allow: set[tuple[str, str, str]],
               min_hits: int) -> list[Hit]:
    """The text of HEAD that neither `base` nor `main` has, also when it came in over several commits."""
    return added_hits(blobs, f"{base[:12]}..HEAD", git("rev-parse", "HEAD").strip(), [base, main], index, allow,
                      min_hits)


def scan_commits(base: str | None, index: dict[str, array], min_hits: int) -> int:
    main = rev("refs/remotes/origin/main")
    if main is None:
        print("licence_scan: refs/remotes/origin/main is missing; run `git fetch origin main`", file=sys.stderr)
        return 2
    head = git("rev-parse", "HEAD").strip()
    merge_base = git("merge-base", "HEAD", main).strip()
    on_main = base is None and merge_base == head
    if on_main:
        commits, scope = [head], f"HEAD {head[:12]} is on origin/main, so 1 commit"
    else:
        base = base or merge_base
        commits = git("rev-list", "--reverse", "HEAD", "--not", base, main).split()
        scope = f"{len(commits)} commits after {base[:12]}"
    allow = allowed(show("HEAD", ALLOW_FILE))
    blobs = Blobs()
    try:
        hits = commit_hits(blobs, commits, index, allow, min_hits)
        if not on_main:
            reported = {(hit.path, hit.part) for hit in hits}
            hits += [hit for hit in range_hits(blobs, base, main, index, allow, min_hits)
                     if (hit.path, hit.part) not in reported]
    finally:
        blobs.close()
    for hit in hits:
        print(f"HIT\t{hit.label}\t{hit.path}\t{hit.part}\t{hit.shingles} shingles\tsha256={hit.sha256}")
    print(f"licence_scan: {scope}, {len(hits)} file and part hits to fix")
    return 1 if hits else 0


def scan_tree(index: dict[str, array], min_hits: int) -> int:
    main = rev("refs/remotes/origin/main")
    allow = allowed(show("HEAD", ALLOW_FILE))
    names = [n for n in git("ls-tree", "-r", "-z", "--name-only", "HEAD").split("\0") if n]
    blobs = Blobs()
    bad = inherited = 0
    try:
        for name in names:
            if Path(name).name.startswith("._"):
                continue
            raw = blobs.get("HEAD", name)
            text = decode(raw)
            if text is None:
                continue
            found = {part: hits for part, hits in part_hits(shingle_hashes(text), index).items()
                     if len(hits) >= min_hits}
            if not found:
                continue
            on_main = shingle_hashes(decode(blobs.get(main, name)) or "")
            digest = hashlib.sha256(raw).hexdigest()
            for part, hits in found.items():
                if (name, part, digest) in allow:
                    state = "allowed"
                elif len(hits - on_main) < min_hits:
                    state, inherited = "inherited", inherited + 1
                else:
                    state, bad = "HIT", bad + 1
                print(f"{state}\t{name}\t{part}\t{len(hits)} shingles\tsha256={digest}")
    finally:
        blobs.close()
    print(f"licence_scan: {len(names)} files at HEAD, {bad} file and part hits to fix, {inherited} inherited from main")
    return 1 if bad else 0


PACK_LICENCES = {
    "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "CC0-1.0", "MIT", "MIT-0", "OFL-1.1", "Unicode-3.0", "Zlib",
}
# Each row has the pack in the column 1 and the licence in the column 5.
PACK_SOURCE = "crates/weavon-data/data/font_packs.tsv"
# Each row has the file name in the column 4 and the licence in the column 7.
OFFICE_SOURCE = "crates/weavon-data/data/office_fonts.tsv"
OFFICE_PACK = "office"
PACK_TABLE = "docs/DATA_FILES_LICENCES.md"
PACK_SECTION = "\n## Packs and model weights\n"
PACK_ROW = re.compile(r"^\| `([^`]+)` \| (font|weights) \| [^|]+ \| ([^|]+?) \|$")
PACK_HEADER = ("| Pack |", "| --- |")

HEADER_BYTES = 4096
# `hwp2md` and Marker files have no licence header, so only the index scan finds a copy of them.
CLEAN_SPEC = [
    ("MuPDF, Ghostscript or PyMuPDF", re.compile(r"Artifex Software")),
    ("LibreOffice", re.compile(r"This file is part of the LibreOffice project")),
    ("Calibre", re.compile(r"Kovid Goyal")),
    ("Ultralytics YOLO", re.compile(r"Ultralytics\W+AGPL")),
    ("MinerU", re.compile(r"Copyright \(c\) Opendatalab")),
    ("a copyleft project", re.compile(r"SPDX-License-Identifier:\s*\(?\s*(?:A|L)?GPL-")),
    ("a copyleft project", re.compile(r"GNU (?:Affero |Lesser |Library )?General Public License")),
    ("a copyleft project", re.compile(r"\bLicen[cs]e\s*:\s*(?:GNU )?A?GPL")),
]
CLEAN_SPEC_SKIP = ("third_party/licences/", "LICENSE-", "tools/measure/licence_scan.py", "tools/measure/tests/")


def off_the_list(licence: str) -> bool:
    return any(part not in PACK_LICENCES for part in licence.split(" AND "))


def columns(path: Path, name: int, licence: int) -> list[tuple[str, str]]:
    rows = [line.split("\t") for line in path.read_text(encoding="utf-8").splitlines()]
    if not rows or any(len(row) < licence or not row[licence - 1] for row in rows):
        raise ToolError(f"{path.name} has no row, or a row with no licence")
    return [(row[name - 1], row[licence - 1]) for row in rows]


def pack_problems(root: Path) -> tuple[int, list[str]]:
    font_packs = columns(root / PACK_SOURCE, 1, 5)
    office = columns(root / OFFICE_SOURCE, 4, 7)
    code = {name: (PACK_SOURCE, licence) for name, licence in font_packs}
    code[OFFICE_PACK] = (OFFICE_SOURCE, " AND ".join(sorted({licence for _, licence in office})))
    _, found, section = (root / PACK_TABLE).read_text(encoding="utf-8").partition(PACK_SECTION)
    if not found:
        raise ToolError(f"{PACK_TABLE} has no section '{PACK_SECTION.strip()}'")
    section = section.split("\n## ", 1)[0]
    rows = {}
    problems = [f"{OFFICE_SOURCE}: the file {filename} of the pack {OFFICE_PACK} has the licence {licence}, "
                "which is not on the pack list" for filename, licence in office if licence not in PACK_LICENCES]
    for line in section.splitlines():
        if not line.startswith("|") or line.startswith(PACK_HEADER):
            continue
        if match := PACK_ROW.match(line):
            rows[match[1]] = (match[2], match[3])
        else:
            problems.append(f"{PACK_TABLE}: the row {line} is not | `pack` | font or weights | content | licence |")
    for name, (kind, licence) in rows.items():
        if off_the_list(licence):
            problems.append(f"{PACK_TABLE}: the {kind} pack {name} has the licence {licence}, which is not on the pack list")
        if kind == "font" and name not in code:
            problems.append(f"{PACK_TABLE}: the font pack {name} is not in {PACK_SOURCE}")
    for name, (source, licence) in code.items():
        if name not in rows:
            problems.append(f"{source}: the pack {name} has no row in {PACK_TABLE}")
        elif rows[name][1] != licence:
            problems.append(f"{source}: the pack {name} has the licence {licence}, the table {rows[name][1]}")
        elif off_the_list(licence):
            problems.append(f"{source}: the pack {name} has the licence {licence}, which is not on the pack list")
    return len(rows.keys() | code.keys()), problems


def scan_packs() -> int:
    count, problems = pack_problems(Path(git("rev-parse", "--show-toplevel").strip()))
    for problem in problems:
        print(f"HIT\t{problem}")
    print(f"licence_scan packs: {count} packs, {len(problems)} problems to fix")
    return 1 if problems else 0


def clean_spec_hits(root: Path, names: list[str], allow: set[tuple[str, str, str]]) -> list[str]:
    hits = []
    for name in names:
        path = root / name
        if name.endswith(".md") or name.startswith(CLEAN_SPEC_SKIP) or Path(name).name.startswith("._") or not path.is_file():
            continue
        with open(path, "rb") as file:
            head = file.read(HEADER_BYTES).decode("utf-8", errors="replace")
        for project, pattern in CLEAN_SPEC:
            if pattern.search(head):
                digest = hashlib.sha256(path.read_bytes()).hexdigest()
                if (name, "clean-spec", digest) not in allow:
                    hits.append(f"HIT\t{name}\tthe licence header of {project}\tsha256={digest}")
                break
    return hits


def scan_clean_spec() -> int:
    root = Path(git("rev-parse", "--show-toplevel").strip())
    names = [n for n in git("ls-files", "-z").split("\0") if n]
    allow_file = root / ALLOW_FILE
    allow = allowed(allow_file.read_text(encoding="utf-8") if allow_file.is_file() else "")
    hits = clean_spec_hits(root, names, allow)
    for hit in hits:
        print(hit)
    print(f"licence_scan clean-spec: {len(names)} files, {len(hits)} files to fix")
    return 1 if hits else 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="cmd", required=True)
    b = sub.add_parser("build-index")
    b.add_argument("--src", help="default: $WEAVON_ENV/pandoc-src")
    b.add_argument("--index", help="default: $WEAVON_ENV/licence-index")
    s = sub.add_parser("scan")
    s.add_argument("--base", help="scan the commits after REV (default: the merge base with origin/main, or HEAD alone when HEAD is on origin/main)")
    s.add_argument("--all", action="store_true", help="scan the whole tree at HEAD")
    s.add_argument("--min-hits", type=int, default=MIN_HITS)
    s.add_argument("--index", help="default: $WEAVON_ENV/licence-index")
    sub.add_parser("packs", help="check the licence of each pack and model weight")
    sub.add_parser("clean-spec", help="find the licence header of a project whose code Weavon never copies")
    args = parser.parse_args()
    try:
        if args.cmd == "packs":
            return scan_packs()
        if args.cmd == "clean-spec":
            return scan_clean_spec()
        if args.cmd == "build-index":
            env = env_dir()
            build_index(Path(args.src or env / "pandoc-src"), Path(args.index or env / "licence-index"), env)
            return 0
        index = load_index(Path(args.index or env_dir() / "licence-index"))
        if args.all:
            return scan_tree(index, args.min_hits)
        return scan_commits(args.base, index, args.min_hits)
    except subprocess.CalledProcessError as error:
        print(f"licence_scan: {error}: {error.stderr}", file=sys.stderr)
        return 2
    except ToolError as error:
        print(f"licence_scan: {error}", file=sys.stderr)
        return 2
    except Exception:
        traceback.print_exc()
        return 2


if __name__ == "__main__":
    sys.exit(main())
