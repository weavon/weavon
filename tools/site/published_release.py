"""Checks the package-manager manifests and the README release badge against the published release.

The published release is the `release_assets` object of each benchmark result file in
`benchmarks/results/`. `tools/bench/suite.py` writes it from the GitHub Release, so it
names the version, the archive names, and the SHA-256 of each archive that users download.

The source version in `Cargo.toml` changes before the tag, and the release assets exist
only after it. So these files follow the published release, and the release must be the
source version or the release before it.
"""

from __future__ import annotations

import json
import re
import sys
from dataclasses import dataclass
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "packaging"))

from update_manifests import AUR_TARGETS, HASH, HOMEBREW_TARGETS, RELEASES, SCOOP_TARGET, archive_name  # noqa: E402

REPO = RELEASES.removeprefix("https://github.com/").removesuffix("/releases/download")
SOURCE = "github-release"
FACT = "published_release"
VERSION_RE = re.compile(r"\d+\.\d+\.\d+")

HOMEBREW = "packaging/homebrew/weavon.rb"
HOMEBREW_CORE = "packaging/homebrew-core/weavon.rb"
SCOOP = "packaging/scoop/weavon.json"
WINGET_VERSION = "packaging/winget/Weavon.Weavon.yaml"
WINGET_INSTALLER = "packaging/winget/Weavon.Weavon.installer.yaml"
WINGET_LOCALE = "packaging/winget/Weavon.Weavon.locale.en-US.yaml"
AUR = "packaging/aur/PKGBUILD"
SRCINFO = "packaging/aur/.SRCINFO"
README = "README.md"
RESULTS = "benchmarks/results"
MANIFESTS = (HOMEBREW, HOMEBREW_CORE, SCOOP, WINGET_VERSION, WINGET_INSTALLER, WINGET_LOCALE, AUR, SRCINFO)
BADGE_MARK = "img.shields.io/badge/release-"

HOMEBREW_BLOCKS = {
    ("macos", "arm"): "aarch64-apple-darwin",
    ("macos", "intel"): "x86_64-apple-darwin",
    ("linux", "arm"): "aarch64-unknown-linux-gnu",
    ("linux", "intel"): "x86_64-unknown-linux-gnu",
}
REQUIRED_TARGETS = (*HOMEBREW_TARGETS, SCOOP_TARGET, *AUR_TARGETS.values())


@dataclass(frozen=True)
class Check:
    """One compared value. Line 0 means the whole file."""

    path: str
    line: int
    found: str
    expected: str
    ok: bool


def compare(path: str, line: int, found: str, expected: str) -> Check:
    return Check(path, line, found, expected, found == expected)


@dataclass(frozen=True)
class PublishedRelease:
    version: str
    archives: dict[str, tuple[str, str]]

    @property
    def tag(self) -> str:
        return f"v{self.version}"

    def url(self, target: str) -> str:
        return f"{RELEASES}/{self.tag}/{self.archives[target][0]}"

    def sha256(self, target: str) -> str:
        return self.archives[target][1]

    def stem(self, target: str) -> str:
        return self.archives[target][0].removesuffix(".zip").removesuffix(".tar.gz")


def is_digest(text: str) -> bool:
    return bool(HASH.fullmatch(text)) and text != "0" * 64


def _version_key(version: str) -> tuple[int, ...]:
    return tuple(int(part) for part in version.split("."))


def load_records(root: Path) -> dict[str, dict]:
    """Returns {path: release_assets} of each result file in `RESULTS` that records release assets."""
    records = {}
    for path in sorted((root / RESULTS).glob("*.json")):
        if path.name.startswith("._"):
            continue
        doc = json.loads(path.read_text(encoding="utf-8"))
        if "release_assets" in doc:
            records[path.relative_to(root).as_posix()] = doc["release_assets"]
    return records


def load_release(records: dict[str, dict]) -> tuple[PublishedRelease | None, list[Check]]:
    """Reads the `release_assets` object of each result file. They must name one valid release."""
    checks: list[Check] = []
    parsed: dict[str, PublishedRelease] = {}
    for path, record in sorted(records.items()):
        checks.append(compare(path, 0, str(record.get("source")), SOURCE))
        checks.append(compare(path, 0, str(record.get("repo")), REPO))
        tag = str(record.get("tag"))
        if not (tag.startswith("v") and VERSION_RE.fullmatch(tag[1:])):
            checks.append(compare(path, 0, tag, "a release tag vX.Y.Z"))
            continue
        targets = {str(t.get("target")): t for t in record.get("targets", []) if isinstance(t, dict)}
        archives: dict[str, tuple[str, str]] = {}
        for target in REQUIRED_TARGETS:
            entry = targets.get(target)
            if entry is None:
                checks.append(compare(path, 0, f"no {target} archive", f"the {target} archive"))
                continue
            name = str(entry.get("archive_name"))
            digest = str(entry.get("archive_sha256"))
            checks.append(compare(path, 0, name, archive_name(tag, target)))
            checks.append(Check(path, 0, digest, digest if is_digest(digest) else "a nonzero SHA-256", is_digest(digest)))
            archives[target] = (name, digest)
        if len(archives) == len(REQUIRED_TARGETS):
            parsed[path] = PublishedRelease(tag[1:], archives)
    if not parsed:
        return None, checks
    first_path, release = next(iter(parsed.items()))
    for path, other in parsed.items():
        if other != release:
            checks.append(compare(path, 0, f"{other.tag} {other.archives}", f"the release of {first_path}: {release.tag}"))
    return release, checks


def check_version(version: str, source_version: str, released: list[str], path: str) -> Check:
    """`version` is the source version or the newest released version below it."""
    allowed = [source_version]
    older = [v for v in released if VERSION_RE.fullmatch(v) and _version_key(v) < _version_key(source_version)]
    if older:
        allowed.append(max(older, key=_version_key))
    expected = version if version in allowed else " or ".join(allowed)
    return compare(path, 0, version, expected)


def _lines(root: Path, rel: str) -> list[str]:
    return (root / rel).read_text(encoding="utf-8").splitlines()


def _field(lines: list[str], pattern: str, label: str) -> list[tuple[int, str]]:
    """Returns (line, value) of each match of `pattern`, or one missing entry."""
    rx = re.compile(pattern)
    hits = [(ln, m.group(1)) for ln, line in enumerate(lines, 1) if (m := rx.search(line))]
    return hits or [(0, f"no {label}")]


def check_homebrew(root: Path, release: PublishedRelease) -> list[Check]:
    lines = _lines(root, HOMEBREW)
    checks = [compare(HOMEBREW, ln, v, release.version) for ln, v in _field(lines, r'^  version "([^"]*)"$', "version line")]
    system = cpu = None
    seen: dict[str, tuple[int, str, int, str]] = {}
    pending: tuple[int, str] | None = None
    for ln, line in enumerate(lines, 1):
        if m := re.fullmatch(r"  on_(macos|linux) do", line):
            system = m.group(1)
        elif m := re.fullmatch(r"    on_(arm|intel) do", line):
            cpu = m.group(1)
        elif m := re.fullmatch(r'\s*url "([^"]*)"', line):
            pending = (ln, m.group(1))
        elif (m := re.fullmatch(r'\s*sha256 "([^"]*)"', line)) and pending:
            target = HOMEBREW_BLOCKS.get((system, cpu), f"an unknown block on line {pending[0]}")
            seen[target] = (*pending, ln, m.group(1))
            pending = None
    for target in sorted(set(seen) - set(HOMEBREW_TARGETS)):
        checks.append(compare(HOMEBREW, seen[target][0], seen[target][1], "a url in an on_macos or on_linux block"))
    for target in HOMEBREW_TARGETS:
        if target not in seen:
            checks.append(compare(HOMEBREW, 0, f"no {target} url", release.url(target)))
            continue
        url_ln, url, sha_ln, digest = seen[target]
        checks.append(compare(HOMEBREW, url_ln, url, release.url(target)))
        checks.append(compare(HOMEBREW, sha_ln, digest, release.sha256(target)))
    return checks


def _homebrew_core(root: Path, release: PublishedRelease) -> list[Check]:
    lines = _lines(root, HOMEBREW_CORE)
    source_url = f"https://github.com/{REPO}/archive/refs/tags/{release.tag}.tar.gz"
    checks = [compare(HOMEBREW_CORE, ln, v, source_url) for ln, v in _field(lines, r'^  url "([^"]*)"$', "url line")]
    for ln, digest in _field(lines, r'^  sha256 "([^"]*)"$', "sha256 line"):
        valid = is_digest(digest)
        checks.append(Check(HOMEBREW_CORE, ln, digest, digest if valid else "the nonzero SHA-256 of the source archive", valid))
    return checks


def _scoop(root: Path, release: PublishedRelease) -> list[Check]:
    lines = _lines(root, SCOOP)
    manifest = json.loads("\n".join(lines))
    arch = manifest.get("architecture", {}).get("64bit", {})

    def line_of(key: str, value: object) -> int:
        needle = f'"{key}": {json.dumps(value)}'
        return next((ln for ln, line in enumerate(lines, 1) if needle in line), 0)

    expected = {
        "version": (manifest.get("version"), release.version),
        "url": (arch.get("url"), release.url(SCOOP_TARGET)),
        "hash": (arch.get("hash"), release.sha256(SCOOP_TARGET)),
        "extract_dir": (arch.get("extract_dir"), release.stem(SCOOP_TARGET)),
    }
    return [compare(SCOOP, line_of(key, found), str(found), want) for key, (found, want) in expected.items()]


def _winget(root: Path, release: PublishedRelease, release_date: str) -> list[Check]:
    checks: list[Check] = []
    for rel in (WINGET_VERSION, WINGET_INSTALLER, WINGET_LOCALE):
        for ln, v in _field(_lines(root, rel), r"^PackageVersion:\s*(\S+)\s*$", "PackageVersion"):
            checks.append(compare(rel, ln, v, release.version))
    installer = _lines(root, WINGET_INSTALLER)
    wanted = (
        (r"RelativeFilePath:\s*(\S+)\s*$", "RelativeFilePath", f"{release.stem(SCOOP_TARGET)}\\weavon.exe"),
        (r"InstallerUrl:\s*(\S+)\s*$", "InstallerUrl", release.url(SCOOP_TARGET)),
        (r"InstallerSha256:\s*(\S+)\s*$", "InstallerSha256", release.sha256(SCOOP_TARGET)),
        (r"^ReleaseDate:\s*(\S+)\s*$", "ReleaseDate", release_date),
    )
    for pattern, label, want in wanted:
        for ln, v in _field(installer, pattern, label):
            checks.append(compare(WINGET_INSTALLER, ln, v.lower() if label == "InstallerSha256" else v, want))
    notes = f"https://github.com/{REPO}/releases/tag/{release.tag}"
    for ln, v in _field(_lines(root, WINGET_LOCALE), r"^ReleaseNotesUrl:\s*(\S+)\s*$", "ReleaseNotesUrl"):
        checks.append(compare(WINGET_LOCALE, ln, v, notes))
    return checks


def _aur(root: Path, release: PublishedRelease) -> list[Check]:
    lines = _lines(root, AUR)
    pkgvers = _field(lines, r"^pkgver=(\S*)$", "pkgver line")
    checks = [compare(AUR, ln, v, release.version) for ln, v in pkgvers]
    pkgver = pkgvers[0][1] if pkgvers[0][0] else ""
    fields = {"pkgver": release.version, "pkgrel": _field(lines, r"^pkgrel=(\S+)$", "pkgrel line")[0][1]}
    for arch, target in AUR_TARGETS.items():
        fields[f"source_{arch}"] = release.url(target)
        fields[f"sha256sums_{arch}"] = release.sha256(target)
        for ln, url in _field(lines, rf'^source_{arch}=\("([^"]*)"\)$', f"source_{arch} line"):
            expanded = url.replace("${pkgver}", pkgver).replace("$pkgver", pkgver)
            checks.append(compare(AUR, ln, expanded, release.url(target)))
        for ln, digest in _field(lines, rf"^sha256sums_{arch}=\('([^']*)'\)$", f"sha256sums_{arch} line"):
            checks.append(compare(AUR, ln, digest, release.sha256(target)))
    srcinfo = _lines(root, SRCINFO)
    for key, expected in fields.items():
        for ln, value in _field(srcinfo, rf"^\s*{key} = (\S+)$", key):
            checks.append(compare(SRCINFO, ln, value, expected))
    return checks


def _badge(root: Path, release: PublishedRelease) -> list[Check]:
    checks: list[Check] = []
    for ln, line in enumerate(_lines(root, README), 1):
        if BADGE_MARK not in line:
            continue
        for pattern in (r"/releases/tag/(v[^\"/]+)\"", r'alt="Release (v[^"]+)"', r"/badge/release-(v[0-9.]+)-"):
            found = [m.group(1) for m in re.finditer(pattern, line)] or ["no tag"]
            checks.extend(compare(README, ln, f, release.tag) for f in found)
    return checks


def check_files(root: Path, release: PublishedRelease, release_date: str) -> list[Check]:
    """Compares the manifests and the README release badge with the published release."""
    return [
        *check_homebrew(root, release),
        *_homebrew_core(root, release),
        *_scoop(root, release),
        *_winget(root, release, release_date),
        *_aur(root, release),
        *_badge(root, release),
    ]
