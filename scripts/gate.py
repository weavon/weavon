#!/usr/bin/env python3
"""Single unified verification gate for Weavon.

All local runs (`scripts/gate.sh`), measurement runs (`tools/measure/gate.py`),
and GitHub Actions workflows (`ci.yml`, `release.yml`, `publish.yml`, `pages.yml`)
call this module.

Adding a new check is one entry in `CHECKS`.

Usage:
    python3 -B scripts/gate.py [--profile NAME] [--check NAME ...] [--list]
    scripts/gate.sh [--update-spec] [gate.py options...]
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import time
import tomllib
from dataclasses import dataclass, field
from enum import Enum
from pathlib import Path
from typing import Callable, Iterable

ROOT = Path(__file__).resolve().parent.parent
if str(ROOT / "tools") not in sys.path:
    sys.path.insert(0, str(ROOT / "tools"))
import paths as repo_paths  # noqa: E402
from changelog import join as changelog_join  # noqa: E402
from tool_missing import EXIT_TOOL_MISSING  # noqa: E402

sys.path.insert(0, str(Path(__file__).resolve().parent))
import workflow_audit  # noqa: E402

sys.path.append(str(ROOT / "tools/measure"))
import licence_scan  # noqa: E402
PYTHON = sys.executable

ORACLE_REFERENCE = re.compile(
    r'WEAVON_ORACLE_PANDOC|pandoc-3\.1[34]-arm64|'
    r'Command\s*::\s*new\s*\(\s*(?:b?r#*|b)?"(?:[^"\n]*/)?pandoc"'
)
RUST_STRING_OR_COMMENT = re.compile(
    r'''\br(?P<hashes>#{0,255})"[\s\S]*?"(?P=hashes)|"(?:\\[\s\S]|[^"\\])*"|'''
    r'''\bbr(?P<byte_hashes>#{0,255})"[\s\S]*?"(?P=byte_hashes)|'(?:\\.|[^'\\\n])'|//[^\n]*|/\*'''
)
BLOCK_DELIMITER = re.compile(r"/\*|\*/")

EXPECTED_WEAVON_FEATURES = (
    "format-markdown",
    "format-html",
    "format-latex",
    "format-office",
    "format-epub",
    "format-xml",
    "format-academic",
    "format-wiki",
    "format-markup",
    "citeproc",
    "reader-pdf",
)

# Docs verified with `weavon fmt --check` (exact canonical bytes).
CANONICAL_FMT_DOCS = (
    "SECURITY.md",
    ".github/PULL_REQUEST_TEMPLATE.md",
)

# Tracked docs verified for round-trip AST preservation (`weavon fmt`).
# CODE_OF_CONDUCT.md is external Contributor Covenant text; docs/csl/author-date-behaviour.md
# is a generated probe report.
AST_FMT_SKIP = {
    "CODE_OF_CONDUCT.md",
    "docs/csl/author-date-behaviour.md",
}

RELEASE_BANNED_TERMS = re.compile(
    r"\b("
    r"print[- ]grade|hardened|hardening|ergonomics?|fidelity|"
    r"seamless(ly)?|revolutionary|revolutioni[sz]e|elevate[sd]?|blazing(ly)?|"
    r"game[- ]chang(ing|er)|cutting[- ]edge|unleash|supercharge|effortless(ly)?|"
    r"world[- ]class|best[- ]in[- ]class|next[- ]gen(eration)?|delve|turbocharge|"
    r"lightning[- ]fast|mind[- ]blowing|groundbreaking|reimagined|"
    r"workstream|coordinator|randoc|vertir|wave\s+(?:\d+|[a-z])"
    r")\b",
    re.IGNORECASE,
)
RELEASE_UNPROVED_CLAIMS = re.compile(
    r"\b(zero\s+bugs|bug[- ]free|100%\s+(?:compatible|parity)|"
    r"every\s+remaining\s+unit\s+is\s+an?\s+intentional)\b",
    re.IGNORECASE,
)
RELEASE_FORBIDDEN_CHARS = {
    "!": "exclamation mark",
    "\u2014": "em dash",
    "\u2013": "en dash",
    "\u2018": "curly quote",
    "\u2019": "curly quote",
    "\u201c": "curly quote",
    "\u201d": "curly quote",
}

# Scripts that must delegate to this gate.
GATE_SCRIPTS = {
    "scripts/gate.sh": ("scripts/gate.py",),
    "tools/measure/gate.py": ("scripts/gate.py", "unified_gate"),
}

# The gate calls of each workflow (scripts/workflow_audit.py checks the structure).
# True: the call must be in a job without `if:`, so each run of the workflow runs it.
# False: the call may be in a job with `if:`, because that `if:` turns off the
# publish of the same job too.
GATE_WORKFLOWS: dict[str, dict[str, bool]] = {
    ".github/workflows/ci.yml": {
        "--profile ci": True,
        "--profile platform": True,
        "--profile dist": True,
        "--profile msrv": True,
        "--profile bindings": True,
        "--profile musl": True,
    },
    ".github/workflows/benchmarks.yml": {"--check bench-results": True},
    ".github/workflows/timing.yml": {"--profile timing": True},
    ".github/workflows/font-metrics.yml": {"--profile font-metrics": True},
    ".github/workflows/ignored-tests.yml": {"--check ignored-tests-list": True, "--check ignored-tests": True},
    ".github/workflows/release.yml": {"--profile release": True, "--profile release-build": True},
    ".github/workflows/publish.yml": {
        "--profile publish": True,
        "--profile publish-wheel": False,
        "--profile publish-pypi": False,
        "--profile publish-npm": False,
        "--profile publish-crates": False,
        "--profile publish-vscode": False,
    },
    ".github/workflows/pages.yml": {"--profile pages": True},
    ".github/workflows/docker.yml": {"--check container-image": True},
}

# The pinned versions of the Cargo tools of the gate. To update a pin, change it
# here and in the `tool:` input of each taiki-e/install-action step; the
# workflow-gate-audit check fails until both agree.
PINNED_TOOLS = {"cargo-deny": "0.22.1", "cargo-audit": "0.23.0"}
# The Asciidoctor gem that ci.yml installs for the asciidoc-grid check.
ASCIIDOCTOR_VERSION = "2.0.26"
PINNED_TOOL_INPUT = ",".join(f"{name}@{version}" for name, version in PINNED_TOOLS.items())

# In these profiles, in CI (the CI environment variable) and with --require-tools,
# a check that did not run fails the gate.
STRICT_PROFILES = {"ci", "release", "publish", "security"}


class Status(Enum):
    PASS = "PASS"
    FAIL = "FAIL"
    SKIP = "SKIP"


@dataclass(frozen=True)
class Result:
    """The verdict of one check. A skip always has the reason why the check did not run."""

    status: Status
    reason: str = ""


PASSED = Result(Status.PASS)


def failed(reason: str) -> Result:
    return Result(Status.FAIL, reason)


def skipped(reason: str) -> Result:
    return Result(Status.SKIP, reason)


@dataclass
class GateContext:
    root: Path = ROOT
    profile: str = "local"
    explicit_checks: set[str] = field(default_factory=set)
    update_spec: bool = False
    base: str | None = None
    tag: str | None = None
    notes_file: Path | None = None
    write_notes: Path | None = None
    binary: Path | None = None
    target: str | None = None
    require_tools: bool = False
    require_licence_index: bool = False
    image: str | None = None
    results: Path | None = None
    log_path: Path | None = None

    def skip_fails(self, name: str) -> bool:
        """A skip of the check `name` is a failure: strict run or an explicit --check."""
        return (
            self.require_tools
            or self.profile in STRICT_PROFILES
            or bool(os.environ.get("CI"))
            or name in self.explicit_checks
        )

    def publishes(self) -> bool:
        """The publish profile. A dry run of the publish workflow gets the same verdict."""
        return self.profile == "publish"


ALL_HOSTS = ("linux", "macos", "windows")


def host_os() -> str:
    """The operating system of this machine: linux, macos or windows."""
    system = platform.system().lower()
    return {"darwin": "macos"}.get(system, system)


@dataclass(frozen=True)
class Check:
    name: str
    run: Callable[[GateContext], Result]
    profiles: tuple[str, ...]
    summary: str
    # The operating systems where the check runs. A profile on a different
    # system does not select the check, and the gate prints that it is not for this host.
    hosts: tuple[str, ...] = ALL_HOSTS
    # Returns why the check does not apply to this run (for example no C ABI
    # library for a musl target), or None. The gate prints the reason.
    not_for: Callable[[GateContext], str | None] | None = None


def evaluate(check: Check, ctx: GateContext) -> Result:
    """Runs `check`. In a strict run a skip becomes a failure."""
    result = check.run(ctx)
    if result.status is Status.SKIP and ctx.skip_fails(check.name):
        return failed(f"did not run: {result.reason}")
    return result


def run_cmd(
    argv: list[str],
    ctx: GateContext,
    *,
    cwd: Path | None = None,
    env: dict[str, str] | None = None,
    capture: bool = False,
) -> tuple[int, str]:
    merged_env = {**os.environ, **(env or {})}
    work_dir = cwd or ctx.root
    if argv[0] == PYTHON:
        script = next((arg for arg in argv[1:] if not arg.startswith("-")), "")
        note(ctx, f"Python {platform.python_version()} at {PYTHON} runs {script}")
    if ctx.log_path is not None:
        with open(ctx.log_path, "a", encoding="utf-8") as stream:
            stream.write(f"$ {' '.join(argv)}\n")
            stream.flush()
            if capture:
                proc = subprocess.run(
                    argv,
                    cwd=work_dir,
                    env=merged_env,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.STDOUT,
                    text=True,
                )
                stream.write(proc.stdout)
                return proc.returncode, proc.stdout
            proc = subprocess.run(
                argv,
                cwd=work_dir,
                env=merged_env,
                stdout=stream,
                stderr=subprocess.STDOUT,
            )
            return proc.returncode, ""
    if capture:
        proc = subprocess.run(
            argv,
            cwd=work_dir,
            env=merged_env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
        )
        return proc.returncode, proc.stdout
    proc = subprocess.run(argv, cwd=work_dir, env=merged_env)
    return proc.returncode, ""


def cmd_check(
    argv: list[str],
    *,
    env: dict[str, str] | None = None,
    tool_from_checkout: bool = False,
) -> Callable[[GateContext], Result]:
    def _run(ctx: GateContext) -> Result:
        if tool_from_checkout:
            code, _ = run_cmd([*argv, "--root", str(ctx.root)], ctx, cwd=ROOT, env=env)
        else:
            code, _ = run_cmd(argv, ctx, env=env)
        if code == EXIT_TOOL_MISSING:
            return skipped(f"{' '.join(argv)[:160]} reports a missing tool (exit {EXIT_TOOL_MISSING})")
        return PASSED if code == 0 else failed(f"exit code {code} of {' '.join(argv)[:160]}")

    return _run


def visible(paths: Iterable[Path]) -> list[Path]:
    """Sorted paths without the `._` companion files that macOS writes on exFAT and FAT drives."""
    return sorted(p for p in paths if not p.name.startswith("._"))


TEMP_FEATURES = ("named pipes", "symbolic links", "hard links", "file modes")


def missing_temp_features(folder: Path) -> list[str]:
    """The features of TEMP_FEATURES that the tests need and `folder` does not keep.

    An exFAT or FAT drive has none of them, so the tests that make a named pipe,
    a link or a private file fail there with ENOTSUP or a wrong mode.
    """
    try:
        probe = Path(tempfile.mkdtemp(prefix="weavon-probe-", dir=folder))
    except OSError:
        return ["a new folder"]
    missing: list[str] = []
    try:
        steps = (
            ("named pipes", lambda: os.mkfifo(probe / "pipe")),
            ("symbolic links", lambda: os.symlink("file", probe / "link")),
            ("hard links", lambda: os.link(probe / "file", probe / "hard")),
        )
        (probe / "file").write_bytes(b"")
        for name, step in steps:
            try:
                step()
            except OSError:
                missing.append(name)
        try:
            os.chmod(probe / "file", 0o640)
            if (probe / "file").stat().st_mode & 0o777 != 0o640:
                missing.append("file modes")
        except OSError:
            missing.append("file modes")
    finally:
        shutil.rmtree(probe, ignore_errors=True)
    return missing


def choose_temp_folder(current: Path, root: Path = ROOT) -> tuple[Path | None, str]:
    """A temporary folder for the tests and the line that explains a change of it.

    The result is `current` with an empty line when it keeps each feature of
    TEMP_FEATURES. Otherwise it is the first good folder of the Cargo target
    directory and /tmp, or None with the error line.
    """
    missing = missing_temp_features(current)
    if not missing:
        return current, ""
    names = missing[0] if len(missing) == 1 else f"{', '.join(missing[:-1])} or {missing[-1]}"
    cause = f"the temporary folder {current} has no {names}"
    tried = [str(current)]
    for candidate in (repo_paths.cargo_target_dir(root=root) / "tmp", Path("/tmp")):
        try:
            candidate.mkdir(parents=True, exist_ok=True)
        except OSError:
            continue
        tried.append(str(candidate))
        if not missing_temp_features(candidate):
            return candidate, f"{cause}, so the tests use {candidate}"
    return None, (
        f"{cause}, and no other folder has them (tried {', '.join(tried)}). "
        "Set TMPDIR to a folder on a POSIX file system (APFS, ext4) and run the gate again"
    )


def note(ctx: GateContext, message: str) -> None:
    if ctx.log_path is not None:
        with open(ctx.log_path, "a", encoding="utf-8") as stream:
            stream.write(f"{message}\n")
    else:
        print(f"gate: {message}", flush=True)


def target_dir(ctx: GateContext) -> Path:
    return repo_paths.cargo_target_dir(root=ctx.root)


def weavon_binary(ctx: GateContext) -> Path:
    if ctx.binary is not None:
        return ctx.binary
    env_bin = os.environ.get("WEAVON_BIN")
    if env_bin:
        return Path(env_bin)
    return repo_paths.cargo_binary("weavon", "debug", root=ctx.root)


def ensure_weavon_binary(ctx: GateContext) -> tuple[Path | None, str | None]:
    binary = weavon_binary(ctx)
    if binary.is_file():
        return binary, None
    code, _ = run_cmd(
        ["cargo", "build", "--locked", "--quiet", "-p", "weavon-cli", "--bin", "weavon"],
        ctx,
    )
    if code != 0 or not binary.is_file():
        return None, f"failed to build weavon binary at {binary}"
    return binary, None


def without_rust_comments(source: str) -> str:
    parts = []
    start = 0
    while token := RUST_STRING_OR_COMMENT.search(source, start):
        parts.append(source[start:token.start()])
        text = token.group()
        end = token.end()
        if text == "/*":
            depth = 1
            for delimiter in BLOCK_DELIMITER.finditer(source, end):
                depth += 1 if delimiter.group() == "/*" else -1
                if depth == 0:
                    end = delimiter.end()
                    break
            else:
                end = len(source)
        if text.startswith("/"):
            parts.append(" " + "\n" * source.count("\n", token.start(), end))
        else:
            parts.append(text)
        start = end
    parts.append(source[start:])
    return "".join(parts)


def check_no_oracle_call(ctx: GateContext) -> Result:
    root = ctx.root
    tracked: list[str] = []
    deleted: set[str] = set()
    untracked: list[str] = []
    if (root / ".git").exists():
        proc = subprocess.run(
            ["git", "ls-files", "-z", "--", "crates"],
            cwd=root,
            capture_output=True,
            text=True,
        )
        if proc.returncode == 0:
            tracked = [entry for entry in proc.stdout.split("\0") if entry]
        proc_del = subprocess.run(
            ["git", "ls-files", "--deleted", "-z", "--", "crates"],
            cwd=root,
            capture_output=True,
            text=True,
        )
        if proc_del.returncode == 0:
            deleted = {entry for entry in proc_del.stdout.split("\0") if entry}
        proc_untracked = subprocess.run(
            ["git", "ls-files", "--others", "--exclude-standard", "-z", "--", "crates"],
            cwd=root,
            capture_output=True,
            text=True,
        )
        if proc_untracked.returncode == 0:
            untracked = [entry for entry in proc_untracked.stdout.split("\0") if entry]
    else:
        crates_dir = root / "crates"
        if crates_dir.is_dir():
            tracked = [str(p.relative_to(root)) for p in sorted(crates_dir.rglob("*.rs"))]
    files = list(dict.fromkeys(tracked + untracked))
    matches = []
    for name in files:
        if not name:
            continue
        path = Path(name)
        if (
            path.suffix != ".rs"
            or path.name.startswith("._")
            or any(part in {"weavon-harness", "tests", "fuzz", "benches"} for part in path.parts)
        ):
            continue
        full_path = root / path
        if name in deleted and not full_path.is_file():
            continue
        try:
            source = full_path.read_text(encoding="utf-8")
        except (OSError, UnicodeError) as error:
            return failed(f"cannot read {name}: {error}")
        code = without_rust_comments(source)
        if match := ORACLE_REFERENCE.search(code):
            line = code.count("\n", 0, match.start()) + 1
            matches.append(f"{name}:{line}: {match.group()}")
    if ctx.log_path is not None:
        ctx.log_path.write_text("".join(f"{m}\n" for m in matches), encoding="utf-8")
    return failed(f"found an oracle reference in {matches[0]}") if matches else PASSED


def check_licence_scan(ctx: GateContext) -> Result:
    try:
        licence_scan.load_index(repo_paths.env_dir(ctx.root) / "licence-index")
    except licence_scan.ToolError as error:
        if ctx.require_licence_index or ctx.profile in {"maintainer", "measure"}:
            return failed(f"licence scan index missing: {error}")
        return skipped(f"no local licence index: {error}")
    argv = [PYTHON, "-I", "tools/measure/licence_scan.py", "scan"]
    if ctx.base:
        argv += ["--base", ctx.base]
    code, _ = run_cmd(argv, ctx)
    return PASSED if code == 0 else failed(f"licence_scan failed with exit code {code}")


def check_workflow_gate_audit(ctx: GateContext) -> Result:
    missing: list[str] = []
    for rel_path, tokens in GATE_SCRIPTS.items():
        path = ctx.root / rel_path
        if not path.is_file():
            missing.append(f"{rel_path}: file missing")
        elif not all(tok in path.read_text(encoding="utf-8") for tok in tokens):
            missing.append(f"{rel_path}: does not delegate to scripts/gate.py")
    for rel_path, calls in GATE_WORKFLOWS.items():
        if not (ctx.root / rel_path).is_file():
            missing.append(f"{rel_path}: file missing")
            continue
        missing.extend(workflow_audit.audit_workflow(ctx.root, rel_path, calls))
    release_path = ctx.root / ".github/workflows/release.yml"
    if release_path.is_file() and "--generate-notes" in release_path.read_text(encoding="utf-8"):
        missing.append(".github/workflows/release.yml: must not fall back to unchecked --generate-notes")
    missing.extend(workflow_audit.stale_non_check_steps(ctx.root))
    missing.extend(workflow_audit.tool_pins(ctx.root, "taiki-e/install-action@", PINNED_TOOL_INPUT))
    wf_dir = ctx.root / ".github/workflows"
    if wf_dir.is_dir():
        for wf in sorted(wf_dir.iterdir()):
            rel = wf.relative_to(ctx.root).as_posix()
            if wf.name.startswith("._") or wf.suffix not in {".yml", ".yaml"} or rel in GATE_WORKFLOWS:
                continue
            missing.extend(workflow_audit.audit_workflow(ctx.root, rel, {}))
    if missing:
        for item in missing:
            note(ctx, f"FAIL {item}")
        return failed(f"workflow gate audit failed ({len(missing)} issues): {missing[0]}")
    return PASSED


def declared_msrv(root: Path) -> str:
    cargo = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
    return str(cargo["workspace"]["package"]["rust-version"])


def check_msrv_metadata(ctx: GateContext) -> Result:
    root = ctx.root
    try:
        msrv = declared_msrv(root)
    except (OSError, KeyError, tomllib.TOMLDecodeError) as error:
        return failed(f"cannot read workspace rust-version from Cargo.toml: {error}")
    if not re.fullmatch(r"\d+\.\d+(?:\.\d+)?", msrv):
        return failed(f"invalid workspace rust-version {msrv!r}")

    errors: list[str] = []
    cargo = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
    for member in cargo.get("workspace", {}).get("members", []):
        manifest = root / member / "Cargo.toml"
        data = tomllib.loads(manifest.read_text(encoding="utf-8"))
        rv = data.get("package", {}).get("rust-version")
        if rv != {"workspace": True} and rv != msrv:
            errors.append(f"{member}/Cargo.toml rust-version={rv!r} != {msrv!r}")

    for binding in ("bindings/python/native/Cargo.toml", "bindings/node/native/Cargo.toml"):
        manifest = root / binding
        if manifest.is_file():
            data = tomllib.loads(manifest.read_text(encoding="utf-8"))
            rv = data.get("package", {}).get("rust-version")
            if rv != msrv:
                errors.append(f"{binding} rust-version={rv!r} != {msrv!r}")

    readme = root / "README.md"
    if readme.is_file():
        text = re.sub(r"<!-- /?fact(?::[a-z_]+)? -->", "", readme.read_text(encoding="utf-8"))
        match = re.search(r"A source build needs Rust (\d+\.\d+(?:\.\d+)?) or later", text)
        if not match:
            errors.append("README.md is missing the source build Rust version statement")
        elif match.group(1) != msrv:
            errors.append(f"README.md states Rust {match.group(1)}, expected {msrv}")

    if errors:
        for err in errors:
            note(ctx, f"FAIL {err}")
        return failed(f"MSRV metadata mismatch: {errors[0]}")
    return PASSED


def check_msrv_build(ctx: GateContext) -> Result:
    metadata = check_msrv_metadata(ctx)
    if metadata.status is not Status.PASS:
        return metadata
    msrv = declared_msrv(ctx.root)
    commands = [
        # rustup does nothing when the toolchain is already installed.
        ["rustup", "toolchain", "install", msrv, "--profile", "minimal"],
        ["cargo", f"+{msrv}", "check", "--workspace", "--all-targets", "--locked"],
        ["cargo", f"+{msrv}", "check", "--locked", "-p", "weavon", "--no-default-features"],
    ]
    for manifest in ("bindings/python/native/Cargo.toml", "bindings/node/native/Cargo.toml"):
        if (ctx.root / manifest).is_file():
            commands.append(["cargo", f"+{msrv}", "check", "--locked", "--manifest-path", manifest])
    for argv in commands:
        code, _ = run_cmd(argv, ctx)
        if code != 0:
            return failed(f"MSRV {msrv} check failed: {' '.join(argv)} (exit {code})")
    return PASSED


def pinned_tool(ctx: GateContext, name: str) -> Result:
    """PASS when the pinned version of the tool `name` is installed, else a skip with the install command."""
    install = f"cargo install {name} --version {PINNED_TOOLS[name]} --locked"
    if shutil.which(name) is None:
        return skipped(f"{name} is not installed (run: {install})")
    code, out = run_cmd(["cargo", name.removeprefix("cargo-"), "--version"], ctx, capture=True)
    found = re.search(r"(\d+\.\d+\.\d+)", out)
    if code != 0 or not found:
        return failed(f"cannot read the version of {name}: {out.strip()[:200]!r}")
    if found.group(1) != PINNED_TOOLS[name]:
        return skipped(f"{name} {found.group(1)} is installed, the gate pins {PINNED_TOOLS[name]} (run: {install})")
    return PASSED


def check_cargo_deny(ctx: GateContext) -> Result:
    if (tool := pinned_tool(ctx, "cargo-deny")).status is not Status.PASS:
        return tool
    targets = [
        ("Cargo.toml", "deny.toml"),
        ("bindings/python/native/Cargo.toml", "bindings/python/native/deny.toml"),
        ("bindings/node/native/Cargo.toml", "bindings/node/native/deny.toml"),
    ]
    for manifest, config in targets:
        manifest_path = ctx.root / manifest
        if not manifest_path.is_file() or not (ctx.root / config).is_file():
            continue
        argv = [
            "cargo",
            "deny",
            "--locked",
            "check",
            "advisories",
            "licenses",
            "bans",
            "sources",
        ]
        code, _ = run_cmd(argv, ctx, cwd=manifest_path.parent)
        if code != 0:
            return failed(f"cargo deny failed for {manifest} (exit {code})")
    return PASSED


def check_cargo_audit(ctx: GateContext) -> Result:
    if (tool := pinned_tool(ctx, "cargo-audit")).status is not Status.PASS:
        return tool
    for lockfile in (
        "Cargo.lock",
        "bindings/python/native/Cargo.lock",
        "bindings/node/native/Cargo.lock",
    ):
        if not (ctx.root / lockfile).is_file():
            continue
        argv = ["cargo", "audit", "-f", lockfile]
        code, _ = run_cmd(argv, ctx)
        if code != 0:
            return failed(f"cargo audit failed for {lockfile} (exit {code})")
    return PASSED


def check_release_manifests(ctx: GateContext) -> Result:
    root = ctx.root
    tag = (ctx.tag or os.environ.get("RELEASE_TAG") or "").strip()
    expected: str | None = None
    if tag:
        if ctx.publishes() and "-" in tag:
            return failed(f"refusing to publish prerelease tag '{tag}' to stable registries")
        pattern = r"v\d+\.\d+\.\d+" if ctx.publishes() else r"v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?"
        if not re.fullmatch(pattern, tag):
            return failed(f"release tag '{tag}' does not match expected semver tag format")
        expected = tag[1:]
        if (root / ".git").exists():
            head = subprocess.run(
                ["git", "rev-parse", "HEAD"], cwd=root, capture_output=True, text=True
            )
            resolved = subprocess.run(
                ["git", "rev-parse", "--verify", "--quiet", f"refs/tags/{tag}^{{commit}}"],
                cwd=root,
                capture_output=True,
                text=True,
            )
            if resolved.returncode == 0 and head.returncode == 0:
                if resolved.stdout.strip() != head.stdout.strip():
                    return failed(f"tag '{tag}' resolves to {resolved.stdout.strip()}, not HEAD ({head.stdout.strip()})")
    elif ctx.profile in {"release", "publish"}:
        return failed("release tag is required (pass --tag or set RELEASE_TAG)")

    cargo = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
    pyproject = tomllib.loads((root / "bindings/python/pyproject.toml").read_text(encoding="utf-8"))
    node_pkg = json.loads((root / "bindings/node/package.json").read_text(encoding="utf-8"))
    vscode_pkg = json.loads((root / "plugins/vscode/package.json").read_text(encoding="utf-8"))
    py_native = tomllib.loads((root / "bindings/python/native/Cargo.toml").read_text(encoding="utf-8"))
    node_native = tomllib.loads((root / "bindings/node/native/Cargo.toml").read_text(encoding="utf-8"))

    manifests: dict[str, str] = {
        "Cargo.toml [workspace.package]": cargo["workspace"]["package"]["version"],
        "bindings/python/pyproject.toml [project]": pyproject["project"]["version"],
        "bindings/node/package.json": node_pkg["version"],
        "bindings/python/native/Cargo.toml [package]": py_native["package"]["version"],
        "bindings/node/native/Cargo.toml [package]": node_native["package"]["version"],
        "plugins/vscode/package.json": vscode_pkg["version"],
    }

    py_init = root / "bindings/python/weavon/__init__.py"
    if py_init.is_file():
        m = re.search(r'^__version__\s*=\s*"([^"]+)"', py_init.read_text(encoding="utf-8"), re.MULTILINE)
        if not m:
            return failed("bindings/python/weavon/__init__.py is missing __version__")
        manifests["bindings/python/weavon/__init__.py"] = m.group(1)

    for name, version in manifests.items():
        if "-" in version and ctx.publishes():
            return failed(f"refusing to publish prerelease version '{version}' in {name}")
        if expected is not None and version != expected:
            return failed(f"version mismatch in {name}: expected '{expected}' (from tag '{tag}'), found '{version}'")

    unique = set(manifests.values())
    if len(unique) != 1:
        return failed(f"manifest versions disagree across packages: {manifests}")
    workspace_version = next(iter(unique))

    # Verify internal workspace dependency versions match workspace package version.
    for dep_name, spec in cargo.get("workspace", {}).get("dependencies", {}).items():
        if isinstance(spec, dict) and "path" in spec and "version" in spec:
            dep_ver = str(spec["version"]).lstrip("=")
            if dep_ver != workspace_version:
                return failed(
                    f"Cargo.toml [workspace.dependencies].{dep_name} pins {spec['version']!r}, "
                    f"expected {workspace_version!r}"
                )

    verify_script = root / "tools/verify_versions.py"
    if verify_script.is_file():
        argv = [PYTHON, "-B", str(verify_script)]
        if tag:
            argv += ["--tag", tag]
        if not ctx.publishes():
            argv.append("--allow-prerelease")
        code, _ = run_cmd(argv, ctx)
        if code != 0:
            return failed(f"tools/verify_versions.py failed (exit {code})")
    return PASSED


def _strip_code_spans(text: str) -> list[tuple[int, str]]:
    """Returns non-code lines as (line_number, cleaned_text) for prose checks."""
    out: list[tuple[int, str]] = []
    fenced = False
    for number, line in enumerate(text.splitlines(), start=1):
        stripped = line.lstrip()
        if stripped.startswith("```") or stripped.startswith("~~~"):
            fenced = not fenced
            continue
        if fenced:
            continue
        cleaned = re.sub(r"`[^`]*`", "", line)
        cleaned = re.sub(r"https?://\S+", "", cleaned)
        out.append((number, cleaned))
    return out


def validate_release_notes_text(text: str) -> list[str]:
    errors: list[str] = []
    body = text.strip()
    if not body:
        return ["release notes are empty"]
    content_lines = [line for line in body.splitlines() if line.strip() and not line.strip().startswith("#")]
    if not content_lines:
        errors.append("release notes must describe what the release adds, changes, or fixes")
    for number, line in _strip_code_spans(body):
        for char, label in RELEASE_FORBIDDEN_CHARS.items():
            if char in line:
                errors.append(f"line {number}: contains forbidden {label} ({char!r})")
        if m := RELEASE_BANNED_TERMS.search(line):
            errors.append(f"line {number}: contains banned marketing or internal term {m.group(0)!r}")
        if m := RELEASE_UNPROVED_CLAIMS.search(line):
            errors.append(f"line {number}: contains unproved blanket claim {m.group(0)!r}")
    return errors


def _read_tag_notes(root: Path, tag: str) -> tuple[str | None, str | None]:
    obj_type = subprocess.run(
        ["git", "cat-file", "-t", f"refs/tags/{tag}"],
        cwd=root,
        capture_output=True,
        text=True,
    )
    if obj_type.returncode != 0:
        return None, f"git tag refs/tags/{tag} not found"
    if obj_type.stdout.strip() != "tag":
        return None, f"tag '{tag}' is a lightweight tag; use an annotated tag with checked release notes"
    msg = subprocess.run(
        ["git", "tag", "-l", "--format=%(contents)", tag],
        cwd=root,
        capture_output=True,
        text=True,
    )
    if msg.returncode != 0:
        return None, f"cannot read tag message for '{tag}'"
    lines = []
    for line in msg.stdout.splitlines():
        if line.startswith("-----BEGIN PGP SIGNATURE-----") or line.startswith("-----BEGIN SSH SIGNATURE-----"):
            break
        lines.append(line)
    return "\n".join(lines).strip() + "\n", None


def _check_changelog_section(root: Path, version: str) -> str | None:
    changelog = root / "CHANGELOG.md"
    if not changelog.is_file():
        return "CHANGELOG.md is missing"
    text = changelog.read_text(encoding="utf-8")
    pattern = re.compile(rf"^## \[{re.escape(version)}\]", re.MULTILINE)
    match = pattern.search(text)
    if not match:
        return f"CHANGELOG.md has no section for version [{version}]"
    rest = text[match.end():]
    next_heading = re.search(r"^## \[", rest, re.MULTILINE)
    section = rest[:next_heading.start()] if next_heading else rest
    if not any(line.lstrip().startswith("- ") for line in section.splitlines()):
        return f"CHANGELOG.md section [{version}] has no list entries"
    return None


def check_release_notes(ctx: GateContext) -> Result:
    tag = (ctx.tag or os.environ.get("RELEASE_TAG") or "").strip()
    notes_text: str | None = None
    if ctx.notes_file is not None:
        try:
            notes_text = ctx.notes_file.read_text(encoding="utf-8")
        except OSError as error:
            return failed(f"cannot read release notes file {ctx.notes_file}: {error}")
    elif tag:
        notes_text, err = _read_tag_notes(ctx.root, tag)
        if err:
            return failed(err)
    else:
        return skipped("no release tag (--tag or RELEASE_TAG) and no --notes-file")

    errors = validate_release_notes_text(notes_text or "")
    if tag and "-" not in tag and re.fullmatch(r"v\d+\.\d+\.\d+", tag):
        changelog_err = _check_changelog_section(ctx.root, tag[1:])
        if changelog_err:
            errors.append(changelog_err)
    if errors:
        for err in errors:
            note(ctx, f"FAIL release-notes: {err}")
        return failed(f"release notes check failed: {errors[0]}")
    if ctx.write_notes is not None and notes_text is not None:
        ctx.write_notes.parent.mkdir(parents=True, exist_ok=True)
        ctx.write_notes.write_text(notes_text, encoding="utf-8")
    return PASSED


def check_changelog_fragments(ctx: GateContext) -> Result:
    try:
        changelog_join.unreleased_text(ctx.root)
        base_ref = os.environ.get("GITHUB_BASE_REF")
        if not base_ref:
            return PASSED
        merge_base = subprocess.run(
            ["git", "merge-base", "HEAD", f"origin/{base_ref}"], cwd=ctx.root, capture_output=True, text=True
        )
        if merge_base.returncode != 0:
            return failed(f"git merge-base HEAD origin/{base_ref} failed: {merge_base.stderr.strip()}")
        old = subprocess.run(
            ["git", "show", f"{merge_base.stdout.strip()}:CHANGELOG.md"], cwd=ctx.root, capture_output=True, text=True
        )
        if old.returncode != 0:
            return failed(f"cannot read CHANGELOG.md at the merge base: {old.stderr.strip()}")
        new = (ctx.root / "CHANGELOG.md").read_text(encoding="utf-8")
        if changelog_join.split_unreleased(old.stdout).unreleased.strip() != changelog_join.split_unreleased(new).unreleased.strip():
            return failed(
                "the pull request changes the [Unreleased] section of CHANGELOG.md. "
                "Add a fragment to changelog.d/ instead, as changelog.d/README.md tells"
            )
    except (changelog_join.FragmentError, OSError) as error:
        return failed(str(error))
    return PASSED


def check_changelog_released(ctx: GateContext) -> Result:
    try:
        text = changelog_join.unreleased_text(ctx.root)
    except (changelog_join.FragmentError, OSError) as error:
        return failed(str(error))
    if text:
        return failed(
            "changelog.d/ or the [Unreleased] section of CHANGELOG.md has entries. "
            "Run python3 tools/changelog/join.py --release VERSION before you make the tag"
        )
    return PASSED


def check_facts(ctx: GateContext) -> Result:
    script = ctx.root / "tools/site/check_facts.py"
    if not script.is_file():
        return skipped("tools/site/check_facts.py is missing")
    code, _ = run_cmd([PYTHON, "-B", "tools/site/check_facts.py", "--root", str(ctx.root)], ctx)
    return PASSED if code == 0 else failed(f"tools/site/check_facts.py failed (exit {code})")


RECORD_TESTS = (
    "records::",
    "tests::a_skipped_unit_fails_the_gate_and_names_its_cause",
    "tests::without_the_oracle_a_unit_that_needs_its_data_files_is_skipped_and_fails_the_run",
    "tests::a_stored_unit_with_another_fingerprint_is_a_stale_record",
)
RECORD_TEST_COUNT = 8


def check_record_labels(ctx: GateContext) -> Result:
    argv = ["cargo", "test", "--locked", "-p", "weavon-harness", "--lib", "--", *RECORD_TESTS]
    code, out = run_cmd(argv, ctx, capture=True)
    if ctx.log_path is None and out:
        sys.stdout.write(out)
    if code != 0:
        return failed(f"a record check of weavon-harness failed (exit {code})")
    if f"test result: ok. {RECORD_TEST_COUNT} passed" not in out:
        return failed(f"the {RECORD_TEST_COUNT} record checks of weavon-harness did not all run")
    return PASSED


def check_oracle_stamps(ctx: GateContext) -> Result:
    # Calls the entry points built on branch fix/pandoc-3.14-proof:
    # 1. `tests::the_declared_oracle_is_the_pandoc_version_that_weavon_emulates` in weavon-harness
    #    proves spec/inventory/oracle.json matches weavon_core::PANDOC_VERSION and has a SHA-256.
    # 2. `records::tests::every_stored_record_names_the_declared_oracle` in weavon-harness
    #    checks every stored oracle record and every conformance/expected/*.json file against
    #    spec/inventory/oracle.json.
    # 3. `weavon-cli --test conformance` runs `weavon_harness::check_baseline`.
    for harness_test in (
        "tests::the_declared_oracle_is_the_pandoc_version_that_weavon_emulates",
        "records::tests::every_stored_record_names_the_declared_oracle",
    ):
        argv = [
            "cargo",
            "test",
            "--locked",
            "-p",
            "weavon-harness",
            "--lib",
            harness_test,
            "--",
            "--exact",
        ]
        code, out = run_cmd(argv, ctx, capture=True)
        if ctx.log_path is None and out:
            sys.stdout.write(out)
        if code != 0:
            return failed(f"oracle check {harness_test} failed (exit {code})")
        if "test result: ok. 1 passed; 0 failed" not in out:
            return failed(
                f"oracle check test {harness_test} did not run "
                "(merge fix/pandoc-3.14-proof before releasing)"
            )
    code, out = run_cmd(
        ["cargo", "test", "--locked", "-p", "weavon-cli", "--test", "conformance"],
        ctx,
        capture=True,
    )
    if ctx.log_path is None and out:
        sys.stdout.write(out)
    if code != 0:
        return failed(f"conformance oracle-stamp and baseline check failed (exit {code})")
    return PASSED


def check_site_assets(ctx: GateContext) -> Result:
    root = ctx.root
    cname = root / "site/CNAME"
    if not cname.is_file() or cname.read_text(encoding="utf-8").strip() != "weavon.org":
        return failed("site/CNAME must equal weavon.org")

    for name in ("install.sh", "install.ps1"):
        path = root / "site" / name
        if not path.is_file() or path.stat().st_size == 0:
            return failed(f"site/{name} is missing or empty; run python3 tools/site/build_site.py")
        text = path.read_text(encoding="utf-8")
        if "https://weavon.org" not in text:
            return failed(f"site/{name} must reference https://weavon.org")
    first_line = (root / "site/install.sh").read_text(encoding="utf-8").splitlines()[0]
    if not first_line.startswith("#!/bin/sh"):
        return failed("site/install.sh must start with #!/bin/sh")

    code, _ = run_cmd([PYTHON, "-B", "tools/site/indexnow_ping.py", "--dry-run"], ctx)
    if code != 0:
        return failed(f"indexnow_ping.py --dry-run failed (exit {code})")

    if shutil.which("node") is None:
        return skipped("node is not on PATH, so the site JavaScript syntax was not checked")
    js_files = sorted(
        p for p in (root / "site").glob("*.js") if not p.name.startswith("._")
    )
    esm = root / "site/wasm/weavon.mjs"
    if esm.is_file():
        js_files.append(esm)
    for js_file in js_files:
        proc = subprocess.run(
            ["node", "--check", "--input-type=module"],
            input=js_file.read_bytes(),
            cwd=root,
            capture_output=True,
        )
        if proc.returncode != 0:
            return failed(f"JS syntax check failed for {js_file.relative_to(root)}: {proc.stderr.decode('utf-8', 'replace').strip()}")
    return PASSED


def check_site_wasm(ctx: GateContext) -> Result:
    wasm = ctx.root / "site/wasm/weavon_wasm.wasm"
    if not wasm.is_file():
        return failed("site/wasm/weavon_wasm.wasm is missing (the pages workflow builds it)")
    magic = wasm.read_bytes()[:4]
    if magic != b"\x00asm":
        return failed(f"site/wasm/weavon_wasm.wasm is not a WebAssembly module ({magic.hex()})")
    return PASSED


def check_cargo_features(ctx: GateContext) -> Result:
    manifest = tomllib.loads((ctx.root / "crates/weavon/Cargo.toml").read_text(encoding="utf-8"))
    declared = sorted(
        name for name in manifest.get("features", {}) if name not in {"default", "all-formats"}
    )
    missing = sorted(set(EXPECTED_WEAVON_FEATURES) - set(declared))
    if missing:
        return failed(f"crates/weavon/Cargo.toml is missing expected features: {', '.join(missing)}")

    combos: list[list[str]] = [["cargo", "check", "--locked", "-p", "weavon", "--no-default-features"]]
    for feature in declared:
        combos.append(
            ["cargo", "check", "--locked", "-p", "weavon", "--no-default-features", "--features", feature]
        )
    combos.append(
        ["cargo", "clippy", "--locked", "-p", "weavon-cli", "--no-default-features", "--", "-D", "warnings"]
    )
    combos.append(
        [
            "cargo",
            "test",
            "--locked",
            "-p",
            "weavon",
            "--features",
            "reader-pdf",
            "convert_bytes_handles_1000_random_and_truncated_inputs_per_binary_format",
        ]
    )
    for argv in combos:
        code, _ = run_cmd(argv, ctx)
        if code != 0:
            return failed(f"feature check failed: {' '.join(argv)} (exit {code})")

    code, out = run_cmd(
        ["cargo", "tree", "--locked", "-p", "weavon-cli", "--no-default-features", "--features", "server", "-e", "normal"],
        ctx,
        capture=True,
    )
    if code != 0:
        return failed(f"cargo tree failed (exit {code})")
    if "weavon-lua" in out:
        return failed("weavon-cli with --no-default-features --features server must not pull in weavon-lua")
    return PASSED


def missing_wasm_target(ctx: GateContext) -> Result | None:
    """A skip when rustup is present and the wasm32-unknown-unknown target is not installed."""
    if shutil.which("rustup") is None:
        return None
    code, out = run_cmd(["rustup", "target", "list", "--installed"], ctx, capture=True)
    if code == 0 and "wasm32-unknown-unknown" not in out.split():
        return skipped("the wasm32-unknown-unknown target is not installed (rustup target add wasm32-unknown-unknown)")
    return None


def check_wasm(ctx: GateContext) -> Result:
    if missing := missing_wasm_target(ctx):
        return missing
    for argv, env in (
        (
            ["cargo", "check", "--locked", "-p", "weavon-wasm", "--target", "wasm32-unknown-unknown"],
            {"RUSTFLAGS": "-D warnings"},
        ),
        (
            ["cargo", "check", "--locked", "-p", "weavon-wasm", "--features", "pdf", "--target", "wasm32-unknown-unknown"],
            {"RUSTFLAGS": "-D warnings"},
        ),
        (["cargo", "test", "--locked", "-p", "weavon-wasm", "--features", "all-formats"], None),
    ):
        code, _ = run_cmd(argv, ctx, env=env)
        if code != 0:
            return failed(f"wasm check failed: {' '.join(argv)} (exit {code})")
    return PASSED


def check_rust_tests(ctx: GateContext) -> Result:
    local_baseline = ctx.root / "target/harness/local-baseline.json"
    harness_bin = repo_paths.cargo_binary("weavon-harness", "debug", root=ctx.root)
    if ctx.update_spec and not local_baseline.exists():
        code, _ = run_cmd(
            ["cargo", "test", "--workspace", "--locked", "--", "--skip", "each_unit_of_the_baseline_passes"],
            ctx,
        )
        if code != 0:
            return failed(f"cargo test failed (exit {code})")
        return update_spec_files(ctx, harness_bin)

    code, _ = run_cmd(["cargo", "test", "--workspace", "--locked", "--no-fail-fast"], ctx)
    if code != 0:
        return failed(f"cargo test --workspace failed (exit {code})")
    return update_spec_files(ctx, harness_bin) if ctx.update_spec else PASSED


def update_spec_files(ctx: GateContext, harness_bin: Path) -> Result:
    code, _ = run_cmd(["cargo", "build", "--locked", "--quiet", "-p", "weavon-harness"], ctx)
    if code != 0:
        return failed(f"cargo build weavon-harness failed (exit {code})")
    harness = [str(harness_bin), "run", "--timeout", "20", "--baseline", "spec/baseline.json", "--update-baseline", "--matrix", "spec/capabilities.json"]
    code, _ = run_cmd(harness, ctx)
    if code != 0:
        return failed(f"weavon-harness failed (exit {code})")
    for step in ([], ["--update-facts"], ["--check"]):
        code, _ = run_cmd([PYTHON, "-B", "tools/site/build_site.py", *step], ctx)
        if code != 0:
            return failed(f"{' '.join(['build_site.py', *step])} failed (exit {code})")
    return PASSED


def check_docs_fmt(ctx: GateContext) -> Result:
    binary, err = ensure_weavon_binary(ctx)
    if err or binary is None:
        return failed(err or "no weavon binary")

    # Canonical formatting check on strictly formatted repository docs.
    canonical = [str(ctx.root / rel) for rel in CANONICAL_FMT_DOCS if (ctx.root / rel).is_file()]
    if canonical:
        code, out = run_cmd([str(binary), "fmt", "--check", *canonical], ctx, capture=True)
        if code != 0:
            return failed(f"weavon fmt --check failed (exit {code}): {out.strip()}")

    # AST round-trip preservation across all tracked root and docs/*.md files.
    doc_files: list[Path] = []
    for path in visible(ctx.root.glob("*.md")):
        if not path.name.startswith("._") and path.name not in AST_FMT_SKIP:
            doc_files.append(path)
    docs_dir = ctx.root / "docs"
    if docs_dir.is_dir():
        for path in visible(docs_dir.rglob("*.md")):
            rel = path.relative_to(ctx.root).as_posix()
            if not path.name.startswith("._") and rel not in AST_FMT_SKIP:
                doc_files.append(path)

    for doc in doc_files:
        proc = subprocess.run(
            [str(binary), "fmt", str(doc)],
            cwd=ctx.root,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            text=True,
        )
        if proc.returncode != 0:
            rel = doc.relative_to(ctx.root).as_posix()
            return failed(f"weavon fmt AST check failed on {rel} (exit {proc.returncode}): {proc.stderr.strip()}")
    return PASSED


def check_ecosystem_tests(ctx: GateContext) -> Result:
    binary, err = ensure_weavon_binary(ctx)
    if err or binary is None:
        return failed(err or "no weavon binary")
    env = {"PYTHONDONTWRITEBYTECODE": "1", "WEAVON_BIN": str(binary.resolve())}
    for script in ("tools/measure/test_installers.py", "tools/measure/test_ecosystem.py"):
        code, _ = run_cmd([PYTHON, "-B", "-m", "unittest", script], ctx, env=env)
        if code != 0:
            return failed(f"{script} failed (exit {code})")
    return PASSED


def check_asciidoc_grid(ctx: GateContext) -> Result:
    """Asciidoctor judges each native inline mark of the AsciiDoc writer (tools/asciidoc-grid)."""
    if shutil.which("ruby") is None:
        return skipped("ruby is not installed (the check needs the asciidoctor gem)")
    binary, err = ensure_weavon_binary(ctx)
    if err or binary is None:
        return failed(err or "no weavon binary")
    argv = [
        PYTHON,
        "-B",
        "tools/asciidoc-grid/grid.py",
        "--weavon",
        str(binary),
        "--known",
        "tools/asciidoc-grid/known-failures.tsv",
        "--quiet",
    ]
    env = {"PYTHONDONTWRITEBYTECODE": "1", "WEAVON_ASCIIDOCTOR_VERSION": ASCIIDOCTOR_VERSION}
    code, _ = run_cmd(argv, ctx, env=env)
    return PASSED if code == 0 else failed(f"tools/asciidoc-grid/grid.py failed (exit {code})")


def check_font_metrics(ctx: GateContext) -> Result:
    code, _ = run_cmd(
        [PYTHON, "-B", "-m", "unittest", "discover", "-s", "tools/fonts/tests", "-v"],
        ctx,
        env={"PYTHONDONTWRITEBYTECODE": "1"},
    )
    if code != 0:
        return failed(f"tools/fonts/tests failed (exit {code})")
    result = ctx.root / "target" / "font-metrics.json"
    result.parent.mkdir(parents=True, exist_ok=True)
    result.unlink(missing_ok=True)
    code, out = run_cmd(
        [PYTHON, "-B", "tools/fonts/metric_widths.py", "--all", "--json", str(result)], ctx, capture=True
    )
    if ctx.log_path is None and out:
        sys.stdout.write(out)
    if code not in (0, 1) or not result.is_file():
        return failed(f"tools/fonts/metric_widths.py exited with code {code} and wrote no result")
    rows = json.loads(result.read_text(encoding="utf-8"))["rows"]
    if not any(row["status"] == "measured" for row in rows):
        return failed("tools/fonts/metric_widths.py found no Office font, so it measured no pair")
    return PASSED


def check_install_ps1(ctx: GateContext) -> Result:
    """install.ps1 installs and uninstalls the weavon binary from a local release (Windows)."""
    binary, err = ensure_weavon_binary(ctx)
    if err or binary is None:
        return failed(err or "no weavon binary")
    env = {"PYTHONDONTWRITEBYTECODE": "1", "WEAVON_BIN": str(binary.resolve())}
    argv = [PYTHON, "-B", "-m", "unittest", "-v", "tools/measure/test_installers.py", "-k", "InstallPs1Test"]
    code, _ = run_cmd(argv, ctx, env=env)
    return PASSED if code == 0 else failed(f"install.ps1 install test failed (exit {code})")


GENERATOR_CHECKS = (
    "crates/weavon-html/tools/attributes.py",
    "tools/icc_gen.py",
)


COPIED_FILES = (
    ("crates/weavon-wasm/js/weavon.mjs", "bindings/node/core.mjs"),
    ("crates/weavon-wasm/js/weavon.d.ts", "bindings/node/core.d.ts"),
)


def stale_copies(root: Path) -> list[str]:
    def read(rel: str) -> bytes | None:
        path = root / rel
        return path.read_bytes() if path.is_file() else None

    return [f"cp {source} {copy}" for source, copy in COPIED_FILES if read(source) is None or read(source) != read(copy)]


def check_generated_files(ctx: GateContext) -> Result:
    stale = [rel for rel in GENERATOR_CHECKS if run_cmd([PYTHON, "-I", rel, "--check"], ctx)[0] != 0]
    copies = stale_copies(ctx.root)
    reasons = []
    if stale:
        reasons.append(f"a stored file differs from the output of {', '.join(stale)}")
    if copies:
        reasons.append(f"a stored copy differs from its source; run {'; '.join(copies)}")
    return failed("; ".join(reasons)) if reasons else PASSED


def check_tool_tests(ctx: GateContext) -> Result:
    folders: list[Path] = []
    if (ctx.root / "scripts/test_gate.py").is_file():
        folders.append(ctx.root / "scripts")
    tool_dirs = sorted(
        {p.parent for p in ctx.root.glob("tools/*/test_*.py") if p.parent.name != "measure"}
        | {p.parent for p in ctx.root.glob("tools/*/tests/test_*.py")}
        | {p.parent for p in ctx.root.glob("crates/*/tools/test_*.py")}
        | {p.parent for p in ctx.root.glob("crates/*/tools/tests/test_*.py")}
    )
    folders.extend(tool_dirs)
    failures: list[str] = []
    for folder in folders:
        code, _ = run_cmd(
            [PYTHON, "-B", "-m", "unittest", "discover", "-s", str(folder)],
            ctx,
            env={"PYTHONDONTWRITEBYTECODE": "1"},
        )
        if code != 0:
            failures.append(folder.relative_to(ctx.root).as_posix())
    extra_scripts = sorted(
        p
        for p in ctx.root.glob("tools/test_*.py")
        if not p.name.startswith("._")
    )
    facts_test = ctx.root / "tools/measure/test_facts.py"
    if facts_test.is_file():
        extra_scripts.append(facts_test)
    for script in extra_scripts:
        rel = script.relative_to(ctx.root).as_posix()
        code, _ = run_cmd(
            [PYTHON, "-B", "-m", "unittest", rel],
            ctx,
            env={"PYTHONDONTWRITEBYTECODE": "1"},
        )
        if code != 0:
            failures.append(rel)
    commit_hook_test = ctx.root / "scripts/hooks/test_commit_msg.py"
    if os.name != "nt" and commit_hook_test.is_file():
        for locale in ("C", "C.UTF-8"):
            code, _ = run_cmd(
                [PYTHON, "-B", "-m", "unittest", "scripts/hooks/test_commit_msg.py"],
                ctx,
                env={"PYTHONDONTWRITEBYTECODE": "1", "LC_ALL": locale},
            )
            if code != 0:
                failures.append(f"scripts/hooks/test_commit_msg.py ({locale})")
    return failed(f"tool tests failed in {', '.join(failures)}") if failures else PASSED


def changed_crates(ctx: GateContext) -> tuple[list[str] | None, str]:
    """The package names of the workspace crates with changes since the merge base with --base (origin/main)."""
    base = ctx.base or "origin/main"
    merge_base = subprocess.run(["git", "merge-base", "HEAD", base], cwd=ctx.root, capture_output=True, text=True)
    if merge_base.returncode != 0:
        return None, f"git merge-base HEAD {base} failed: {merge_base.stderr.strip()}"
    names: set[str] = set()
    for argv in (
        ["git", "diff", "--name-only", merge_base.stdout.strip(), "--"],
        ["git", "ls-files", "--others", "--exclude-standard"],
    ):
        proc = subprocess.run(argv, cwd=ctx.root, capture_output=True, text=True)
        if proc.returncode != 0:
            return None, f"{' '.join(argv)} failed: {proc.stderr.strip()}"
        names.update(line for line in proc.stdout.splitlines() if line)
    members = tomllib.loads((ctx.root / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["members"]
    crates: list[str] = []
    for member in members:
        if any(name == member or name.startswith(member + "/") for name in names):
            manifest = tomllib.loads((ctx.root / member / "Cargo.toml").read_text(encoding="utf-8"))
            crates.append(manifest["package"]["name"])
    workspace_files = {"Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "clippy.toml"}
    if names & workspace_files:
        return [], "a workspace file changed"
    return sorted(crates), base


def check_rust_clippy_changed(ctx: GateContext) -> Result:
    crates, detail = changed_crates(ctx)
    if crates is None:
        return failed(detail)
    if detail == "a workspace file changed":
        argv = ["cargo", "clippy", "--workspace", "--all-targets", "--locked", "--quiet", "--", "-D", "warnings"]
    elif not crates:
        note(ctx, f"rust-clippy-changed: no workspace crate changed since {detail}")
        return PASSED
    else:
        argv = ["cargo", "clippy", "--all-targets", "--locked", "--quiet"]
        for crate in crates:
            argv += ["-p", crate]
        argv += ["--", "-D", "warnings"]
    code, _ = run_cmd(argv, ctx)
    return PASSED if code == 0 else failed(f"exit code {code} of {' '.join(argv)[:200]}")


def check_bench_results(ctx: GateContext) -> Result:
    argv = [PYTHON, "-B", "tools/bench/verify_results.py"]
    if ctx.results is not None:
        results = ctx.results if ctx.results.is_absolute() else ctx.root / ctx.results
        files = visible(results.glob("*.json")) if results.is_dir() else [results]
        if not files:
            return failed(f"no benchmark result file in {ctx.results}")
        argv += [str(f) for f in files]
    code, _ = run_cmd(argv, ctx)
    return PASSED if code == 0 else failed(f"exit code {code} of tools/bench/verify_results.py")


MUSL_TARGET = "x86_64-unknown-linux-musl"


def check_musl_binary(ctx: GateContext) -> Result:
    """A static musl weavon: no ELF interpreter, a Lua filter, the sandbox instruction limit, weavon-lua tests."""
    env = {
        "CC_x86_64_unknown_linux_musl": "musl-gcc",
        "CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER": "musl-gcc",
        "CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_RUSTFLAGS": "-C target-feature=+crt-static",
    }
    if shutil.which("musl-gcc") is None or shutil.which("readelf") is None:
        return skipped("musl-gcc or readelf is not on PATH")
    build = ["cargo", "build", "--locked", "--target", MUSL_TARGET, "-p", "weavon-cli", "--bin", "weavon"]
    code, _ = run_cmd(build, ctx, env=env)
    if code != 0:
        return failed(f"exit code {code} of {' '.join(build)}")
    binary = target_dir(ctx) / MUSL_TARGET / "debug" / "weavon"
    headers = subprocess.run(["readelf", "-l", str(binary)], capture_output=True, text=True)
    if headers.returncode != 0:
        return failed(f"readelf -l {binary} failed: {headers.stderr.strip()}")
    if "INTERP" in headers.stdout:
        return failed(f"{binary} has a dynamic ELF interpreter")
    version = subprocess.run([str(binary), "--version"], capture_output=True, text=True)
    if not version.stdout.startswith("weavon "):
        return failed(f"{binary} --version printed {version.stdout[:80]!r}")
    with tempfile.TemporaryDirectory(prefix="weavon-musl-") as tmp:
        ok = Path(tmp) / "ok.lua"
        ok.write_text('function Str(s) return pandoc.Str(s.text .. "!") end\n', encoding="utf-8")
        run = subprocess.run([str(binary), "-f", "markdown", "-t", "plain", f"--lua-filter={ok}"], input="hello\n", capture_output=True, text=True)
        if run.stdout.strip() != "hello!":
            return failed(f"the Lua filter gave {run.stdout.strip()!r}, expected 'hello!'")
        stop = Path(tmp) / "stop.lua"
        stop.write_text('while true do utf8.len(("a"):rep(1000000)) end\n', encoding="utf-8")
        run = subprocess.run(
            [str(binary), "--compat=native", "--sandbox", "-f", "markdown", "-t", "plain", f"--lua-filter={stop}"],
            input="hello\n", capture_output=True, text=True,
        )
        if run.returncode != 83 or "Lua instruction limit" not in run.stdout + run.stderr:
            return failed(f"the endless Lua filter exited {run.returncode} without the Lua instruction limit message")
    test = ["cargo", "test", "--locked", "--target", MUSL_TARGET, "-p", "weavon-lua", "--lib"]
    code, _ = run_cmd(test, ctx, env=env)
    return PASSED if code == 0 else failed(f"exit code {code} of {' '.join(test)}")


def _host_triple() -> str | None:
    if shutil.which("rustc") is None:
        return None
    proc = subprocess.run(["rustc", "-vV"], capture_output=True, text=True)
    if proc.returncode != 0:
        return None
    for line in proc.stdout.splitlines():
        if line.startswith("host: "):
            return line.split("host: ", 1)[1].strip()
    return None


def check_dist_smoke(ctx: GateContext) -> Result:
    env: dict[str, str] = {"WEAVON_ZOPFLI": "1"}
    rustflags = os.environ.get("RUSTFLAGS", "")
    host = _host_triple()
    if host and "-unknown-linux-" in host:
        env["WEAVON_DIST_LINK"] = "1"
        sysroot = subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip()
        gcc_ld = Path(sysroot) / "lib/rustlib" / host / "bin/gcc-ld"
        if (gcc_ld / "ld.lld").is_file():
            rustflags = f"{rustflags} -C link-arg=-B{gcc_ld} -C link-arg=-fuse-ld=lld".strip()
    cargo_home = os.environ.get("CARGO_HOME") or str(Path.home() / ".cargo")
    rustflags = (
        f"{rustflags} --remap-path-prefix={cargo_home}/registry/src/= "
        f"--remap-path-prefix={ctx.root}=w"
    ).strip()
    env["RUSTFLAGS"] = rustflags

    code, _ = run_cmd(
        ["cargo", "build", "--locked", "--profile", "dist", "-p", "weavon-cli", "--bin", "weavon"],
        ctx,
        env=env,
    )
    if code != 0:
        return failed(f"dist build failed (exit {code})")

    binary = repo_paths.cargo_binary("weavon", "dist", root=ctx.root)
    if not binary.is_file():
        return failed(f"dist binary missing at {binary}")

    ver = subprocess.run([str(binary), "--version"], capture_output=True, text=True)
    if ver.returncode != 0 or not ver.stdout.startswith("weavon "):
        return failed(f"dist --version check failed: {ver.stdout!r} {ver.stderr!r}")

    if os.name != "nt":
        pver = subprocess.run(
            ["bash", "-c", f'exec -a pandoc "{binary}" --version'],
            capture_output=True,
            text=True,
        )
        if pver.returncode != 0 or not pver.stdout.startswith("pandoc 3.14\n"):
            return failed(f"dist pandoc --version check failed: {pver.stdout!r}")

    conv = subprocess.run(
        [str(binary), "-f", "markdown", "-t", "html"],
        input="# Hello\n\n**world**\n",
        capture_output=True,
        text=True,
    )
    if conv.returncode != 0 or '<h1 id="hello">Hello</h1>' not in conv.stdout:
        return failed(f"dist markdown->html smoke failed: {conv.stdout!r} {conv.stderr!r}")
    return PASSED


def release_binary(ctx: GateContext) -> Path:
    """The dist binary: --binary, else target/<--target>/dist/weavon, else target/dist/weavon."""
    if ctx.binary is not None:
        return ctx.binary
    if ctx.target:
        suffix = ".exe" if "-windows-" in ctx.target else ""
        return repo_paths.cargo_target_dir(root=ctx.root) / ctx.target / "dist" / f"weavon{suffix}"
    return repo_paths.cargo_binary("weavon", "dist", root=ctx.root)


def check_binary_size(ctx: GateContext) -> Result:
    binary = release_binary(ctx)
    target = ctx.target or _host_triple()
    if not binary.is_file():
        return failed(f"binary not found for size gate: {binary}")
    argv = [PYTHON, "-B", "tools/measure/size_ledger.py", str(binary)]
    if target:
        argv += ["--target", target]
    code, _ = run_cmd(argv, ctx)
    return PASSED if code == 0 else failed(f"binary size gate failed for {binary} ({target})")


def check_bindings_native(ctx: GateContext) -> Result:
    root = ctx.root
    # 1. PyO3 native extension
    py_manifest = root / "bindings/python/native/Cargo.toml"
    code, _ = run_cmd(["cargo", "build", "--locked", "--manifest-path", str(py_manifest)], ctx)
    if code != 0:
        return failed(f"PyO3 native build failed (exit {code})")
    # The binding crates are their own workspaces. `run_cmd` starts cargo in the root.
    py_target = repo_paths.cargo_target_dir(root=py_manifest.parent, cwd=root) / "debug"
    if sys.platform == "darwin":
        py_src, py_dst = py_target / "lib_native.dylib", "_native.so"
    elif sys.platform == "win32":
        py_src, py_dst = py_target / "_native.dll", "_native.pyd"
    else:
        py_src, py_dst = py_target / "lib_native.so", "_native.so"
    if not py_src.is_file():
        return failed(f"built PyO3 library missing at {py_src}")

    with tempfile.TemporaryDirectory(prefix="weavon-py-native-") as tmp:
        stage = Path(tmp)
        shutil.copytree(root / "bindings/python/weavon", stage / "weavon")
        shutil.copy2(py_src, stage / "weavon" / py_dst)
        (stage / "tests").mkdir()
        staged_test = stage / "tests/test_native.py"
        shutil.copy2(root / "bindings/python/tests/test_native.py", staged_test)
        env = {
            "PYTHONDONTWRITEBYTECODE": "1",
            "PYTHONPATH": str(stage),
            "WEAVON_EXPECT_BACKEND": "native",
        }
        code, _ = run_cmd(
            [PYTHON, "-B", "-m", "unittest", str(staged_test), "-v"],
            ctx,
            cwd=stage,
            env=env,
        )
        if code != 0:
            return failed(f"PyO3 native tests failed (exit {code})")

    # 2. Node.js N-API native addon
    node_manifest = root / "bindings/node/native/Cargo.toml"
    code, _ = run_cmd(["cargo", "build", "--locked", "--manifest-path", str(node_manifest)], ctx)
    if code != 0:
        return failed(f"Node N-API native build failed (exit {code})")
    node_target = repo_paths.cargo_target_dir(root=node_manifest.parent, cwd=root) / "debug"
    if sys.platform == "darwin":
        node_src = node_target / "libweavon_napi.dylib"
    elif sys.platform == "win32":
        node_src = node_target / "weavon_napi.dll"
    else:
        node_src = node_target / "libweavon_napi.so"
    if not node_src.is_file():
        return failed(f"built N-API library missing at {node_src}")

    with tempfile.TemporaryDirectory(prefix="weavon-node-native-") as tmp:
        addon = Path(tmp) / "weavon.node"
        shutil.copy2(node_src, addon)
        env = {
            "WEAVON_EXPECT_BACKEND": "native",
            "WEAVON_NATIVE_PATH": str(addon),
        }
        code, _ = run_cmd(["node", "--test", "bindings/node/tests/test_native.mjs"], ctx, env=env)
        if code != 0:
            return failed(f"Node N-API native tests failed (exit {code})")
    return PASSED


def binding_manifests(root: Path) -> list[Path]:
    found: list[Path] = []
    for folder, subfolders, files in os.walk(root / "bindings"):
        subfolders[:] = [name for name in subfolders if name not in {"node_modules", "target"}]
        if "Cargo.toml" in files and "Cargo.lock" in files:
            found.append(Path(folder) / "Cargo.toml")
    return sorted(found)


def is_offline_cache_miss(cargo_error: str) -> bool:
    stale = "cannot update the lock file" in cargo_error or "needs to be updated" in cargo_error
    return not stale and "offline" in cargo_error.lower()


def check_binding_locks(ctx: GateContext) -> Result:
    if shutil.which("cargo") is None:
        return skipped("cargo is not on the PATH")
    manifests = binding_manifests(ctx.root)
    if not manifests:
        return failed("found no Cargo.toml with a Cargo.lock beside it under bindings/")
    stale: list[str] = []
    uncached: list[str] = []
    for manifest in manifests:
        path = manifest.relative_to(ctx.root).as_posix()
        argv = ["cargo", "metadata", "--locked", "--offline", "--format-version", "1", "--manifest-path", path]
        code, output = run_cmd(argv, ctx, capture=True)
        if code == 0:
            continue
        text = output.strip()[:600]
        if is_offline_cache_miss(text):
            uncached.append(
                f"{path} needs crates that are not in the Cargo cache, so cargo cannot read it offline. "
                f"Run cargo fetch --locked --manifest-path {path} and run the check again. Cargo said {text}"
            )
        else:
            stale.append(f"{path} {text}")
    for message in stale:
        note(ctx, f"FAIL {message}")
    if stale:
        return failed(f"stale or unreadable binding lock file, {stale[0]}")
    if uncached:
        return skipped(uncached[0])
    return PASSED


def c_library_name(host: str | None = None) -> str:
    """The file name of the weavon-c shared library on `host` (default: this machine)."""
    return {"macos": "libweavon_c.dylib", "windows": "weavon_c.dll"}.get(host or host_os(), "libweavon_c.so")


def build_c_library(ctx: GateContext) -> tuple[Path | None, Result]:
    code, _ = run_cmd(["cargo", "build", "--locked", "--quiet", "-p", "weavon-c"], ctx)
    if code != 0:
        return None, failed(f"cargo build -p weavon-c failed (exit {code})")
    library = repo_paths.cargo_target_dir(root=ctx.root) / "debug" / c_library_name()
    if not library.is_file():
        return None, failed(f"the weavon-c library is missing at {library}")
    return library, PASSED


def check_python_binding(ctx: GateContext) -> Result:
    library, result = build_c_library(ctx)
    if library is None:
        return result
    env = {"PYTHONDONTWRITEBYTECODE": "1", "WEAVON_LIB_PATH": str(library.resolve())}
    code, _ = run_cmd([PYTHON, "-B", "-m", "unittest", "discover", "-s", "bindings/python/tests", "-v"], ctx, env=env)
    return PASSED if code == 0 else failed(f"the Python binding tests failed with the C ABI library (exit {code})")


def check_c_abi_rpath(ctx: GateContext) -> Result:
    library, result = build_c_library(ctx)
    if library is None:
        return result
    code, out = run_cmd(["otool", "-D", str(library)], ctx, capture=True)
    lines = out.strip().splitlines()
    install_id = lines[-1].strip() if lines else ""
    if code != 0 or install_id != "@rpath/libweavon_c.dylib":
        return failed(f"{library} has the install name {install_id!r}, expected '@rpath/libweavon_c.dylib'")
    return PASSED


def check_wasm_node(ctx: GateContext) -> Result:
    if shutil.which("node") is None:
        return skipped("node is not on PATH")
    if missing := missing_wasm_target(ctx):
        return missing
    wasm = repo_paths.cargo_target_dir(root=ctx.root) / "wasm32-unknown-unknown/release/weavon_wasm.wasm"
    build = ["cargo", "build", "--locked", "--release", "-p", "weavon-wasm", "--target", "wasm32-unknown-unknown"]
    env = {"WEAVON_WASM_PATH": str(wasm)}
    steps = [
        (build, None),
        (["node", "crates/weavon-wasm/tests/smoke.mjs", str(wasm)], None),
        (build + ["--features", "pdf"], None),
        (["node", "crates/weavon-wasm/tests/smoke.mjs", str(wasm), "--with-pdf"], None),
        # Node 22 does not accept a folder after --test, so each test names its file.
        (["node", "--test", "bindings/node/tests/test_node.mjs"], env),
        (["node", "--test", "bindings/node/tests/test_vite.mjs"], env),
        (["node", "--test", "bindings/node/tests/test_ast_and_loader.mjs"], env),
    ]
    for argv, step_env in steps:
        code, _ = run_cmd(argv, ctx, env=step_env)
        if code != 0:
            return failed(f"{' '.join(argv)} failed (exit {code})")
    return PASSED


def check_vscode_extension(ctx: GateContext) -> Result:
    if shutil.which("node") is None:
        return skipped("node is not on PATH")
    binary, err = ensure_weavon_binary(ctx)
    if err or binary is None:
        return failed(err or "no weavon binary")
    code, _ = run_cmd(["node", "--check", "plugins/vscode/extension.js"], ctx)
    if code != 0:
        return failed(f"node --check plugins/vscode/extension.js failed (exit {code})")
    code, out = run_cmd(
        ["node", "--test", "plugins/vscode/test/extension.test.js"],
        ctx,
        env={"WEAVON_BIN": str(binary.resolve())},
        capture=True,
    )
    if ctx.log_path is None and out:
        sys.stdout.write(out)
    if code != 0:
        return failed(f"the VS Code extension tests failed (exit {code})")
    if re.search(r"(?m)^# skipped [1-9]", out):
        return failed("a VS Code extension test was skipped although WEAVON_BIN was set")
    return PASSED


def check_neovim_plugin(ctx: GateContext) -> Result:
    if shutil.which("luajit") is None:
        return skipped("luajit is not on PATH")
    code, _ = run_cmd(["luajit", "plugins/weavon.nvim/tests/test_weavon.lua"], ctx)
    return PASSED if code == 0 else failed(f"the Neovim plugin tests failed (exit {code})")


def check_vim_plugin(ctx: GateContext) -> Result:
    if shutil.which("vim") is None:
        return skipped("vim is not on PATH")
    probe = subprocess.run(["vim", "--version"], capture_output=True, text=True,
                           errors="replace", check=False)
    if probe.returncode != 0 or "+job" not in probe.stdout or "+channel" not in probe.stdout:
        return skipped("vim lacks +job or +channel")
    with tempfile.TemporaryDirectory() as temp:
        log = Path(temp) / "vim-weavon.log"
        code, out = run_cmd(
            ["vim", "-Nu", "NONE", "-es", "-S", "plugins/vim-weavon/tests/test_weavon.vim"],
            ctx,
            env={"WEAVON_VIM_TEST_LOG": str(log)},
            capture=True,
        )
        text = log.read_text(encoding="utf-8", errors="replace") if log.is_file() else ""
        detail = text
        if out and out not in text:
            detail = (detail + "\n" + out).strip()
    if code != 0 or "not ok" in text or "ok " not in text:
        return failed(f"the Vim plugin tests failed (exit {code}): {detail or 'no output'}")
    return PASSED


def _target(ctx: GateContext) -> str:
    return ctx.target or _host_triple() or ""


def _exported_symbols(ctx: GateContext, library: Path, target: str) -> tuple[str | None, str]:
    if "-apple-darwin" in target:
        argv = ["nm", "-gU", str(library)]
    elif "-linux-" in target:
        argv = ["nm", "-D", "--defined-only", str(library)]
    else:
        return library.read_bytes().decode("latin-1"), ""
    code, out = run_cmd(argv, ctx, capture=True)
    return (out if code == 0 else None), " ".join(argv)


C_ABI_SYMBOLS = (
    "weavon_version",
    "weavon_list_input_formats",
    "weavon_list_output_formats",
    "weavon_cancel_token_new",
    "weavon_convert_options_default",
    "weavon_convert_ex",
)

C_ABI_SMOKE = r"""#include "weavon.h"
#include <stdio.h>
#include <string.h>
int main(void) {
    const char *src = "# Hi\n";
    WeavonConvertOptions opts = weavon_convert_options_default();
    opts.standalone = 1;
    WeavonResult res = weavon_convert_ex((const uint8_t *)src, strlen(src), "markdown", "html", &opts);
    if (res.status != WEAVON_OK || res.data == NULL || strstr((const char *)res.data, "<!DOCTYPE html>") == NULL) {
        weavon_result_free(&res);
        return 1;
    }
    weavon_result_free(&res);
    printf("ok %s\n", weavon_version());
    return 0;
}
"""


def c_abi_not_built(ctx: GateContext) -> str | None:
    target = _target(ctx)
    if target.endswith("-unknown-linux-musl"):
        return f"the release has no C ABI library for {target}"
    return None


def check_c_abi_library(ctx: GateContext) -> Result:
    """The release C ABI library in target/<target>/dist-lib: files, install name, exports, a C program."""
    target = _target(ctx)
    lib_dir = repo_paths.cargo_target_dir(root=ctx.root) / target / "dist-lib"
    if "-apple-darwin" in target:
        library, extra = lib_dir / "libweavon_c.dylib", lib_dir / "libweavon_c.a"
    elif "-linux-gnu" in target:
        library, extra = lib_dir / "libweavon_c.so", lib_dir / "libweavon_c.a"
    elif "-windows-msvc" in target:
        library, extra = lib_dir / "weavon_c.dll.lib", lib_dir / "weavon_c.dll"
    else:
        return failed(f"no C ABI library rule for the target {target!r}")
    for path in (library, extra):
        if not path.is_file():
            return failed(f"{path} is missing (build it with cargo build --profile dist-lib --target {target} -p weavon-c)")
    if "-apple-darwin" in target:
        code, out = run_cmd(["otool", "-D", str(library)], ctx, capture=True)
        lines = out.strip().splitlines()
        if code != 0 or not lines or lines[-1].strip() != "@rpath/libweavon_c.dylib":
            return failed(f"{library} has an unexpected install name: {lines[-1] if lines else out!r}")
    exported, how = _exported_symbols(ctx, library, target)
    if exported is None:
        return failed(f"{how} failed")
    for symbol in C_ABI_SYMBOLS:
        if "-windows-" in target:
            present = symbol in exported
        else:
            present = re.search(rf"(?m)\s_?{re.escape(symbol)}(?:@\S*)?$", exported) is not None
        if not present:
            return failed(f"{library} is missing the exported symbol {symbol}")
    if "-apple-darwin" not in target:
        return PASSED
    # A C program links the library from a different folder through its @rpath install name.
    with tempfile.TemporaryDirectory(prefix="weavon-c-smoke-") as tmp:
        work = Path(tmp)
        (work / "relocated").mkdir()
        shutil.copy2(library, work / "relocated" / library.name)
        (work / "smoke.c").write_text(C_ABI_SMOKE, encoding="utf-8")
        code, _ = run_cmd(
            ["cc", "-std=c99", "-Wall", "-Wextra", "-Werror", "-I", str(ctx.root / "crates/weavon-c/include"),
             str(work / "smoke.c"), "-L", str(work / "relocated"), "-lweavon_c",
             f"-Wl,-rpath,{work / 'relocated'}", "-o", str(work / "smoke")],
            ctx,
        )
        if code != 0:
            return failed(f"the C smoke program does not compile against {library} (exit {code})")
        env = {key: value for key, value in os.environ.items() if not key.startswith("DYLD_")}
        proc = subprocess.run([str(work / "smoke")], capture_output=True, text=True, env=env)
        if proc.returncode != 0 or not proc.stdout.startswith("ok "):
            return failed(f"the C smoke program failed: {proc.stdout!r} {proc.stderr!r}")
    return PASSED


def _run_binary(binary: Path, args: list[str], stdin: str = "") -> subprocess.CompletedProcess:
    return subprocess.run([str(binary), *args], input=stdin, capture_output=True, text=True)


def _elf_checks(ctx: GateContext, binary: Path, target: str) -> Result:
    code, sections = run_cmd(["readelf", "-S", "-W", str(binary)], ctx, capture=True)
    if code != 0:
        return failed(f"readelf -S failed on {binary}")
    if re.search(r"\s\.eh_frame(_hdr)?\s", sections):
        return failed(f"{binary} still contains .eh_frame or .eh_frame_hdr")
    if target.endswith("-unknown-linux-musl"):
        code, headers = run_cmd(["readelf", "-l", "-W", str(binary)], ctx, capture=True)
        if code != 0:
            return failed(f"readelf -l failed on {binary}")
        if "INTERP" in headers:
            return failed(f"{binary} has a dynamic ELF interpreter")
        _, dynamic = run_cmd(["readelf", "-d", str(binary)], ctx, capture=True)
        if "(NEEDED)" in dynamic:
            return failed(f"{binary} has dynamic shared library dependencies")
        if target.startswith("aarch64-"):
            loads = [line.split() for line in headers.splitlines() if line.split()[:1] == ["LOAD"]]
            if not loads:
                return failed(f"{binary} has no LOAD segments")
            for fields in loads:
                align = int(fields[-1], 0)
                if align < 16384 or align % 16384:
                    return failed(f"{binary} has a LOAD segment alignment {fields[-1]}, not a multiple of 16384")
    return PASSED


def check_release_binary(ctx: GateContext) -> Result:
    """The release binary of --target: its format, its start, a Lua error and conversions."""
    target = _target(ctx)
    binary = release_binary(ctx)
    if not binary.is_file():
        return failed(f"the release binary is missing at {binary}")
    if "-apple-darwin" in target:
        code, out = run_cmd(["otool", "-l", str(binary)], ctx, capture=True)
        if code != 0 or "LC_DYLD_CHAINED_FIXUPS" not in out:
            return failed(f"{binary} has no chained fixups (LC_DYLD_CHAINED_FIXUPS)")
    elif "-linux-" in target:
        result = _elf_checks(ctx, binary, target)
        if result.status is not Status.PASS:
            return result
    version = _run_binary(binary, ["--version"])
    if version.returncode != 0 or not version.stdout.startswith("weavon "):
        return failed(f"{binary} --version printed {version.stdout!r} {version.stderr!r}")
    with tempfile.TemporaryDirectory(prefix="weavon-release-") as tmp:
        work = Path(tmp)
        (work / "fail.lua").write_text('function Str() error("boom-verify") end\n', encoding="utf-8")
        lua = _run_binary(binary, ["-f", "markdown", "-t", "html", f"--lua-filter={work / 'fail.lua'}"], "hello\n")
        if lua.returncode != 83 or "boom-verify" not in lua.stdout + lua.stderr:
            return failed(f"a Lua filter error must exit with 83 and name the error, got {lua.returncode}: {lua.stderr!r}")
        html = _run_binary(binary, ["-f", "markdown", "-t", "html"], "# Hello\n\n**world**\n")
        if '<h1 id="hello">Hello</h1>' not in html.stdout:
            return failed(f"markdown to html printed {html.stdout!r} {html.stderr!r}")
        (work / "in").mkdir()
        (work / "in/a.md").write_text("# One\n", encoding="utf-8")
        (work / "in/b.md").write_text("# Two\n", encoding="utf-8")
        batch = _run_binary(
            binary,
            ["build", "-j", "2", "--no-cache", "--to", "html", "--output-dir", str(work / "out"),
             str(work / "in/a.md"), str(work / "in/b.md")],
        )
        if batch.returncode != 0:
            return failed(f"weavon build -j 2 failed: {batch.stderr!r}")
        for name, heading in (("a", '<h1 id="one">One</h1>'), ("b", '<h1 id="two">Two</h1>')):
            out = work / "out" / f"{name}.html"
            if not out.is_file() or heading not in out.read_text(encoding="utf-8"):
                return failed(f"weavon build wrote no {heading} to {out}")
    return PASSED


def _licence_files(root: Path) -> list[str]:
    return sorted(p.name for p in (root / "third_party/licences").glob("*.txt") if not p.name.startswith("._"))


def _missing_members(names: list[str], required: list[str]) -> list[str]:
    return [req for req in required if not any(name == req or name.endswith(f"/{req}") for name in names)]


PYTHON_SMOKE = (
    "import weavon; from weavon import compat; assert weavon.__version__ == weavon.version(); "
    "html = weavon.convert('**hello**', 'html', 'markdown'); "
    "assert html.strip() == '<p><strong>hello</strong></p>', repr(html); "
    "full = compat.convert_text('# Hi', 'html', extra_args=['--standalone']); "
    "assert '<!DOCTYPE html>' in full; print(weavon.version(), html.strip())"
)

PEP600_LIBRARY = re.compile(
    r"^(libc|libm|libdl|libpthread|librt|libgcc_s|linux-vdso|linux-gate)\.so\.[0-9]+$"
    r"|^ld-linux(-[a-z0-9_-]+)?\.so\.[0-9]+$"
)


def check_python_wheel(ctx: GateContext) -> Result:
    """The platform wheel in dist/: tag, files, PEP 600 libraries, twine, and an install in a clean venv."""
    import zipfile

    target = _target(ctx)
    host = {"apple-darwin": "macos", "windows": "windows"}
    lib_name = c_library_name(next((v for k, v in host.items() if k in target), "linux"))
    wheels = visible((ctx.root / "dist").glob("*.whl"))
    if len(wheels) != 1:
        return failed(f"expected 1 wheel in dist/, found {[w.name for w in wheels]}")
    wheel = wheels[0]
    if wheel.name.endswith("-none-any.whl"):
        return failed(f"{wheel.name} is a py3-none-any wheel with a native library")
    with zipfile.ZipFile(wheel) as archive:
        names = archive.namelist()
    licences = _licence_files(ctx.root)
    if not licences:
        return failed("third_party/licences/*.txt is empty")
    required = [f"weavon/{lib_name}", "LICENSE-MIT", "LICENSE-APACHE", "THIRD_PARTY_NOTICES.md"]
    for name in licences:
        required += [f"third_party/licences/{name}", f"weavon/third_party/licences/{name}"]
    if missing := _missing_members(names, required):
        return failed(f"{wheel.name} is missing {missing[0]}")
    library = ctx.root / "bindings/python/weavon" / lib_name
    if "-linux-" in target:
        glibc = subprocess.run(["ldd", "--version"], capture_output=True, text=True)
        match = re.search(r"(\d+)\.(\d+)\s*$", glibc.stdout.splitlines()[0] if glibc.stdout else "")
        if not match:
            return failed("cannot read the glibc version from ldd --version")
        tag = f"manylinux_{match.group(1)}_{match.group(2)}_{target.split('-')[0]}"
        if not wheel.name.endswith(f"-{tag}.whl"):
            return failed(f"{wheel.name} does not have the platform tag {tag} of this glibc")
        code, out = run_cmd(["ldd", str(library)], ctx, capture=True)
        if code != 0:
            return failed(f"ldd {library} failed")
        for line in filter(None, (raw.strip() for raw in out.splitlines())):
            if "not found" in line:
                return failed(f"missing shared library dependency: {line}")
            if not PEP600_LIBRARY.match(os.path.basename(line.split()[0])):
                return failed(f"non-PEP-600 shared library dependency in {library}: {line}")
    elif "-apple-darwin" in target:
        code, out = run_cmd(["otool", "-D", str(library)], ctx, capture=True)
        lines = out.strip().splitlines()
        if code != 0 or not lines or lines[-1].strip() != "@rpath/libweavon_c.dylib":
            return failed(f"{library} has an unexpected install name")
    code, _ = run_cmd([PYTHON, "-m", "twine", "check", "--strict", str(wheel)], ctx)
    if code != 0:
        return failed(f"twine check --strict failed for {wheel.name} (exit {code})")
    with tempfile.TemporaryDirectory(prefix="weavon-wheel-") as tmp:
        venv = Path(tmp) / "venv"
        code, _ = run_cmd([PYTHON, "-m", "venv", str(venv)], ctx)
        if code != 0:
            return failed("cannot create a clean virtual environment")
        venv_python = venv / ("Scripts/python.exe" if os.name == "nt" else "bin/python")
        code, _ = run_cmd(
            [str(venv_python), "-m", "pip", "install", "--no-index", "--find-links", str(wheel.parent), "weavon"], ctx
        )
        if code != 0:
            return failed(f"pip cannot install {wheel.name} (exit {code})")
        env = {key: value for key, value in os.environ.items() if key != "WEAVON_LIB_PATH"}
        proc = subprocess.run([str(venv_python), "-c", PYTHON_SMOKE], cwd=tmp, env=env, capture_output=True, text=True)
        if proc.returncode != 0:
            return failed(f"the installed wheel fails the smoke test: {proc.stdout!r} {proc.stderr!r}")
    return PASSED


def check_python_sdist(ctx: GateContext) -> Result:
    """dist/ before the PyPI upload: 5 platform wheels, 1 source distribution with each file, twine."""
    import tarfile

    dist = ctx.root / "dist"
    wheels = visible(dist.glob("*.whl"))
    sdists = visible(dist.glob("*.tar.gz"))
    if any(w.name.endswith("-none-any.whl") for w in wheels):
        return failed("dist/ holds a py3-none-any wheel")
    if len(wheels) != 5:
        return failed(f"expected 5 platform wheels in dist/, found {len(wheels)}")
    if len(sdists) != 1:
        return failed(f"expected 1 source distribution in dist/, found {len(sdists)}")
    with tarfile.open(sdists[0], "r:gz") as archive:
        names = archive.getnames()
    required = ["pyproject.toml", "README.md", "weavon/__init__.py", "weavon/_ffi.py",
                "LICENSE-MIT", "LICENSE-APACHE", "THIRD_PARTY_NOTICES.md"]
    for name in _licence_files(ctx.root):
        required += [f"third_party/licences/{name}", f"weavon/third_party/licences/{name}"]
    if missing := _missing_members(names, required):
        return failed(f"{sdists[0].name} is missing {missing[0]}")
    code, _ = run_cmd([PYTHON, "-m", "twine", "check", "--strict", *map(str, wheels + sdists)], ctx)
    return PASSED if code == 0 else failed(f"twine check --strict failed (exit {code})")


NODE_SMOKE = (
    'import("./index.mjs").then(async ({ loadWeavon, CancelToken, ResultCode }) => {'
    ' const w = await loadWeavon();'
    ' const h = w.convert({ input: "**hello**", from: "markdown", to: "html" });'
    ' if (h.trim() !== "<p><strong>hello</strong></p>") throw new Error(h);'
    ' const s = w.convert({ input: "# Hi", to: "html", standalone: true });'
    ' if (!s.includes("content=\\"weavon ")) throw new Error(s);'
    " const t = new CancelToken(); t.cancel();"
    ' try { w.convert({ input: "# Hi", to: "html", cancelToken: t }); throw new Error("expected cancel"); }'
    " catch (e) { if (e.code !== ResultCode.CANCELLED) throw e; } })"
)


def check_npm_package(ctx: GateContext) -> Result:
    """bindings/node as npm would publish it: tests with the packaged module and the packed file list."""
    package = ctx.root / "bindings/node"
    if shutil.which("node") is None or shutil.which("npm") is None:
        return skipped("node or npm is not on PATH")
    if not (package / "weavon_wasm.wasm").is_file():
        return failed("bindings/node/weavon_wasm.wasm is missing (the publish workflow copies it in)")
    env = {key: value for key, value in os.environ.items() if key != "WEAVON_WASM_PATH"}
    for argv in (
        ["node", "--test", "tests/test_node.mjs", "tests/test_vite.mjs", "tests/test_native.mjs", "tests/test_ast_and_loader.mjs"],
        ["node", "-e", NODE_SMOKE],
    ):
        proc = subprocess.run(argv, cwd=package, env=env, capture_output=True, text=True)
        if proc.returncode != 0:
            return failed(f"{' '.join(argv[:2])} failed in bindings/node: {proc.stdout[-400:]!r} {proc.stderr[-400:]!r}")
    proc = subprocess.run(["npm", "pack", "--dry-run"], cwd=package, capture_output=True, text=True)
    listing = proc.stdout + proc.stderr
    if proc.returncode != 0:
        return failed("npm pack --dry-run failed")
    licences = [f"third_party/licences/{name}" for name in _licence_files(package)]
    if not licences:
        return failed("bindings/node/third_party/licences/*.txt is empty")
    for required in ["weavon_wasm.wasm", "LICENSE-MIT", "LICENSE-APACHE", "THIRD_PARTY_NOTICES.md", *licences]:
        if required not in listing:
            return failed(f"npm pack output is missing {required}")
    return PASSED


def check_container_image(ctx: GateContext) -> Result:
    """The pushed container image (--image): weavon, the pandoc name and one conversion."""
    if not ctx.image:
        return failed("container-image needs --image NAME:TAG")
    runs = (
        (["docker", "run", "--rm", ctx.image, "--version"], "", "weavon "),
        (["docker", "run", "--rm", "--entrypoint", "pandoc", ctx.image, "--version"], "", "pandoc "),
        (["docker", "run", "--rm", "-i", ctx.image, "-f", "markdown", "-t", "html"], "# Hello\n", '<h1 id="hello">Hello</h1>'),
    )
    for argv, stdin, expected in runs:
        proc = subprocess.run(argv, input=stdin, capture_output=True, text=True)
        if proc.returncode != 0 or expected not in proc.stdout:
            return failed(f"{' '.join(argv)} printed {proc.stdout[:200]!r} {proc.stderr[:200]!r}")
    return PASSED


# Single canonical check registry. Adding a check is one entry here.
CHECKS: list[Check] = [
    Check("workflow-gate-audit", check_workflow_gate_audit, ("local", "quick", "ci", "platform", "pages", "release", "publish", "measure"), "All workflows invoke the unified gate"),
    Check("rust-fmt", cmd_check(["cargo", "fmt", "--all", "--", "--check"]), ("local", "quick", "ci", "platform", "measure", "precheck"), "Rust formatting"),
    Check("binding-locks", check_binding_locks, ("precheck",), "Each Cargo.lock under bindings/ is current (cargo metadata --locked --offline)"),
    Check("no-oracle-call", check_no_oracle_call, ("local", "quick", "ci", "platform", "release", "publish", "measure"), "No Pandoc oracle calls in library crates"),
    Check("msrv-metadata", check_msrv_metadata, ("local", "quick", "ci", "platform", "msrv", "release", "publish", "measure"), "Single-source MSRV metadata consistency"),
    Check("release-manifests", check_release_manifests, ("local", "quick", "ci", "release", "publish", "measure"), "Package manifest versions and internal workspace pins"),
    Check("notices-check", cmd_check([PYTHON, "-B", "tools/check_notices.py"]), ("local", "ci", "release", "publish", "publish-crates", "measure"), "Crate third-party NOTICE.md coverage"),
    Check("cargo-deny", check_cargo_deny, ("local", "ci", "release", "publish", "security", "measure"), "Dependency advisories, licences, bans, and sources"),
    Check("cargo-audit", check_cargo_audit, ("local", "ci", "release", "publish", "security", "measure"), "RustSec advisory audit"),
    Check("repo-hygiene", cmd_check([PYTHON, "-B", "tools/check_repo_hygiene.py"]), ("local", "quick", "ci", "platform", "release", "publish", "measure", "precheck"), "Ratcheted repository hygiene: stale Pandoc versions, old names, local paths"),
    Check("adr-records", cmd_check([PYTHON, "-B", "tools/check_adrs.py"]), ("local", "quick", "ci", "platform", "release", "publish", "measure", "precheck"), "docs/adr/ index, record status and required record sections"),
    Check("adr-crates", cmd_check([PYTHON, "-B", "tools/adr/check_crates.py"]), ("local", "quick", "ci", "platform", "release", "publish", "measure", "precheck"), "Crate rows, layers and plane arrows of docs/adr/0006 and 0005 match cargo metadata"),
    Check("site-build", cmd_check([PYTHON, "-B", "tools/site/build_site.py", "--check"]), ("local", "ci", "platform", "pages", "release", "publish", "measure", "precheck"), "site/ matches site generator output"),
    Check("issues-tidy", cmd_check([PYTHON, "-B", "tools/issues_tidy.py", "--check"]), ("local", "quick", "ci", "platform", "release", "publish", "measure", "precheck"), "docs/ISSUES.md table sorting and closed rows"),
    Check("generated-files", check_generated_files, ("local", "quick", "ci", "platform", "release", "publish", "measure", "precheck"), "Generated files match the output of their generator"),
    # The licence index is private to the maintainer machine, so CI does not list this check.
    Check("licence-scan", check_licence_scan, ("local", "maintainer", "measure", "precheck"), "Copyleft shingle scan"),
    Check("weakened-checks", cmd_check([PYTHON, "-B", "tools/check_repo_hygiene.py", "--weakened"], tool_from_checkout=True), ("local", "quick", "ci"), "No ignore mark, skip, exclusion or baseline number gets weaker without a register or issue id"),
    Check("site-recorded", cmd_check([PYTHON, "-B", "tools/site/build_site.py", "--check", "--require-recorded"]), ("release", "publish"), "No unrecorded benchmark or parity result file before a release"),
    Check("facts-check", check_facts, ("local", "quick", "release", "publish", "measure"), "Single-source repository facts"),
    Check("site-assets", check_site_assets, ("ci", "pages"), "Hosted site assets, CNAME, JS syntax, and IndexNow"),
    Check("site-wasm", check_site_wasm, ("pages",), "The site WebAssembly module is a WebAssembly file"),
    Check("site-seo", cmd_check([PYTHON, "-B", "-m", "unittest", "tools/measure/test_site_seo.py"], env={"PYTHONDONTWRITEBYTECODE": "1"}), ("local", "ci", "platform", "pages", "release", "publish", "measure"), "Static site SEO and integrity suite"),
    Check("changelog-fragments", check_changelog_fragments, ("local", "quick", "ci"), "Changelog fragments parse, and a pull request does not edit [Unreleased] in CHANGELOG.md"),
    Check("changelog-released", check_changelog_released, ("release", "publish"), "No changelog fragment and no [Unreleased] line at a release tag"),
    Check("release-notes", check_release_notes, ("release", "publish"), "Annotated tag release notes and CHANGELOG checks"),
    Check("record-labels", check_record_labels, ("local", "quick", "ci"), "Each stored oracle record names the declared oracle, and a skipped unit fails the run", hosts=("linux", "macos")),
    Check("oracle-stamps", check_oracle_stamps, ("release", "publish"), "Stored oracle records match spec/inventory/oracle.json"),
    Check("rust-clippy-changed", check_rust_clippy_changed, ("quick",), "Clippy lints of the crates that changed since --base (origin/main)"),
    Check("rust-clippy", cmd_check(["cargo", "clippy", "--workspace", "--all-targets", "--locked", "--quiet", "--", "-D", "warnings"]), ("local", "ci", "platform", "measure"), "Clippy lints across workspace"),
    Check("rust-doc", cmd_check(["cargo", "doc", "--workspace", "--no-deps", "--locked", "--quiet"], env={"RUSTDOCFLAGS": "-D warnings"}), ("local", "ci", "platform", "measure"), "Rustdoc warnings check", hosts=("linux", "macos")),
    Check("c-abi-build", cmd_check(["cargo", "build", "--locked", "--quiet", "-p", "weavon-c"]), ("local", "ci", "platform", "measure"), "Build weavon-c staticlib for C ABI tests"),
    Check("rust-tests", check_rust_tests, ("local", "ci", "platform"), "Workspace tests and conformance baseline"),
    Check("cargo-features", check_cargo_features, ("ci",), "All 11 Cargo feature sets and server isolation"),
    Check("wasm-check", check_wasm, ("ci",), "WebAssembly wasm32 build and all-formats tests"),
    Check("docs-fmt", check_docs_fmt, ("local", "ci", "release"), "weavon fmt --check and AST round-trip on repo docs"),
    Check("ecosystem-tests", check_ecosystem_tests, ("local", "ci", "release", "publish"), "Installer and ecosystem integration tests"),
    Check("bench-results", check_bench_results, ("local", "ci", "measure"), "Benchmark result files: fields, medians, inputs, and a measured commit in the history"),
    Check("wallclock-tests", cmd_check([PYTHON, "-B", "tools/wallclock_tests.py"]), ("local", "quick", "ci", "platform", "measure"), "No test outside the timing profile asserts on a wall-clock time"),
    Check("timing-tests", cmd_check([PYTHON, "-B", "tools/timing_tests.py"], tool_from_checkout=True), ("timing",), "Real time limits of the guarded tests, one test at a time, a failed test run 3 times"),
    Check("ignored-tests-list", cmd_check(["cargo", "test", "--workspace", "--release", "--", "--ignored", "--list", "--format", "terse"]), ("ignored",), "List the ignored tests that the weekly job runs"),
    Check("ignored-tests", cmd_check(["cargo", "test", "--workspace", "--release", "--no-fail-fast", "--", "--ignored"]), ("ignored",), "The ignored tests, with the oracle and the Pandoc test folder (weekly job)"),
    Check("asciidoc-grid", check_asciidoc_grid, ("local", "ci"), "Asciidoctor judges the native inline marks of the AsciiDoc writer"),
    Check("font-metrics", check_font_metrics, ("font-metrics",), "Advance widths of each Office font against its open font (tools/fonts/)"),
    Check("install-ps1", check_install_ps1, ("platform",), "install.ps1 installs and uninstalls a local release", hosts=("windows",)),
    Check("tool-tests", check_tool_tests, ("local", "ci", "release", "publish", "measure"), "Python tool unit tests"),
    Check("dist-smoke", check_dist_smoke, ("dist",), "Stripped dist build and CLI smoke tests"),
    Check("binary-size", check_binary_size, ("dist", "release-build"), "Per-target binary size ledger gate"),
    Check("msrv-check", check_msrv_build, ("msrv",), "Compile workspace and native bindings on declared MSRV"),
    Check("musl-binary", check_musl_binary, ("musl",), "Static musl binary: no ELF interpreter, a Lua filter, the sandbox limit, weavon-lua tests", hosts=("linux",)),
    Check("bindings-native", check_bindings_native, ("bindings",), "Build and test PyO3 and Node N-API native bindings"),
    Check("python-binding", check_python_binding, ("local", "ci"), "Python binding tests with the C ABI library"),
    Check("wasm-node", check_wasm_node, ("local", "ci"), "WebAssembly modules and the Node binding in Node.js"),
    Check("vscode-extension", check_vscode_extension, ("local", "ci", "publish-vscode"), "VS Code extension tests against the weavon program"),
    Check("neovim-plugin", check_neovim_plugin, ("local", "ci"), "Neovim plugin tests in LuaJIT"),
    Check("vim-plugin", check_vim_plugin, ("local", "ci"), "Vim plugin tests in Vim"),
    Check("c-abi-rpath", check_c_abi_rpath, ("local", "platform"), "The macOS weavon-c library has the install name @rpath/libweavon_c.dylib", hosts=("macos",)),
    Check("release-binary", check_release_binary, ("release-build",), "Release binary of --target: format, chained fixups, start, Lua error, conversions"),
    Check("c-abi-library", check_c_abi_library, ("release-build",), "Release C ABI library of --target: files, install name, exports, C program", not_for=c_abi_not_built),
    Check("python-wheel", check_python_wheel, ("publish-wheel",), "Platform wheel in dist/: tag, files, PEP 600 libraries, twine, clean install"),
    Check("python-sdist", check_python_sdist, ("publish-pypi",), "PyPI upload set in dist/: 5 wheels, the source distribution, twine"),
    Check("npm-package", check_npm_package, ("publish-npm",), "npm package: tests with the packaged module and the packed file list"),
    Check("container-image", check_container_image, ("container",), "Container image (--image): weavon, pandoc name, one conversion"),
]

CHECKS_BY_NAME: dict[str, Check] = {check.name: check for check in CHECKS}
ALL_PROFILES: tuple[str, ...] = tuple(sorted({p for c in CHECKS for p in c.profiles}))


def checks_for_profile(profile: str, host: str | None = None) -> list[Check]:
    """The checks of `profile`; with `host`, only the checks that run on that system."""
    return [
        check
        for check in CHECKS
        if profile in check.profiles and (host is None or host in check.hosts)
    ]


def _duration(seconds: float) -> str:
    whole = round(seconds)
    return f"{whole // 60}m{whole % 60:02d}s" if whole >= 60 else f"{whole}s"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Run the unified Weavon verification gate.")
    parser.add_argument("--profile", default="local", choices=ALL_PROFILES, help="gate profile to run (quick: the fast checks before a commit)")
    parser.add_argument("--check", dest="checks", action="append", choices=list(CHECKS_BY_NAME), help="run only named check(s)")
    parser.add_argument("--list", action="store_true", help="list checks and profiles, then exit")
    parser.add_argument("--update-spec", action="store_true", help="update spec/baseline.json, spec/capabilities.json, the site and the facts after tests pass")
    parser.add_argument("--base", help="base revision for licence-scan")
    parser.add_argument("--tag", help="release tag to validate (for example v0.3.1)")
    parser.add_argument("--notes-file", type=Path, help="release notes file to validate")
    parser.add_argument("--write-notes", type=Path, help="write verified release notes text to PATH")
    parser.add_argument("--binary", type=Path, help="binary path for binary-size or docs-fmt")
    parser.add_argument("--target", help="target triple for binary-size")
    parser.add_argument("--keep-going", action="store_true", help="run each check after a failure, then fail with the list of failed checks")
    parser.add_argument("--require-tools", action="store_true", help="fail when a check is skipped (always on in CI and in the ci, release, publish and security profiles)")
    parser.add_argument("--image", help="container image NAME:TAG for container-image")
    parser.add_argument("--results", type=Path, help="benchmark result file or folder for bench-results (default: benchmarks/results)")
    parser.add_argument("--require-licence-index", action="store_true", help="fail when local licence index is missing")
    args = parser.parse_args(argv)

    if args.list:
        for check in CHECKS:
            profiles = ", ".join(check.profiles)
            hosts = "" if check.hosts == ALL_HOSTS else f" (only {', '.join(check.hosts)})"
            print(f"{check.name:22s} [{profiles}]{hosts}  {check.summary}")
        return 0

    host = host_os()
    if args.checks:
        selected = [CHECKS_BY_NAME[name] for name in args.checks]
        for check in selected:
            if host not in check.hosts:
                print(f"gate: FAIL at {check.name}: the check runs only on {', '.join(check.hosts)}, not on {host}", file=sys.stderr)
                return 1
    else:
        selected = checks_for_profile(args.profile, host)
        for check in checks_for_profile(args.profile):
            if check not in selected:
                print(f"gate [{args.profile}]: not for this host ({host}): {check.name} runs only on {', '.join(check.hosts)}", flush=True)
    ctx = GateContext(
        root=ROOT,
        profile=args.profile,
        explicit_checks=set(args.checks or ()),
        update_spec=args.update_spec,
        base=args.base,
        tag=args.tag,
        notes_file=args.notes_file,
        write_notes=args.write_notes,
        binary=args.binary,
        target=args.target,
        require_tools=args.require_tools,
        require_licence_index=args.require_licence_index,
        image=args.image,
        results=args.results,
    )
    if os.name != "nt":
        folder, message = choose_temp_folder(Path(tempfile.gettempdir()))
        if folder is None:
            print(f"gate: FAIL: {message}", file=sys.stderr, flush=True)
            return 1
        if message:
            print(f"gate: {message}", flush=True)
            os.environ["TMPDIR"] = str(folder)
            tempfile.tempdir = None
    if not args.checks:
        applicable = []
        for check in selected:
            reason = check.not_for(ctx) if check.not_for else None
            if reason:
                print(f"gate [{args.profile}]: not for this run: {check.name} ({reason})", flush=True)
            else:
                applicable.append(check)
        selected = applicable

    started = time.monotonic()
    skips: list[str] = []
    failures: list[str] = []
    for check in selected:
        t0 = time.monotonic()
        print(f"gate [{args.profile}]: {check.name} ({time.strftime('%H:%M:%S', time.gmtime())} UTC)", flush=True)
        result = evaluate(check, ctx)
        elapsed = _duration(time.monotonic() - t0)
        if result.status is Status.FAIL:
            print(f"gate: FAIL at {check.name} after {elapsed}: {result.reason}", file=sys.stderr, flush=True)
            if not args.keep_going:
                return 1
            failures.append(check.name)
            continue
        if result.status is Status.SKIP:
            skips.append(check.name)
            print(f"gate [{args.profile}]: SKIP {check.name} ({result.reason})", flush=True)
            continue
        print(f"gate [{args.profile}]: PASS {check.name} ({elapsed})", flush=True)

    passed = len(selected) - len(skips) - len(failures)
    total = _duration(time.monotonic() - started)
    if failures:
        print(f"gate: FAIL: {len(failures)} of {len(selected)} checks failed in {total}: {', '.join(failures)}", file=sys.stderr, flush=True)
        return 1
    if skips:
        print(f"gate [{args.profile}]: {passed} checks passed and {len(skips)} did not run ({', '.join(skips)}) in {total}", flush=True)
    else:
        print(f"gate [{args.profile}]: all {passed} checks passed in {total}", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
