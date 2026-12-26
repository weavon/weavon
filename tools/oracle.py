"""The declared Pandoc oracle, for the tools that record oracle results.

`spec/inventory/oracle.json` declares the oracle: the first line of its
`--version` output and the SHA-256 of its binary. A tool that writes oracle
results calls `checked_oracle` before it runs the oracle, and stores the
returned version line in each record that it writes.
"""

from __future__ import annotations

import hashlib
import json
import os
import pathlib
import subprocess

ROOT = pathlib.Path(__file__).resolve().parents[1]
DECLARED = ROOT / "spec/inventory/oracle.json"


def declared() -> dict:
    """Returns the declared oracle as `{"version": ..., "sha256": ...}`."""
    return json.loads(DECLARED.read_text(encoding="utf-8"))


def declared_version() -> str:
    """Returns the declared version line, for example `pandoc 3.15`."""
    return declared()["version"]


def declared_number() -> str:
    """Returns the declared version number, for example `3.15`."""
    return declared_version().removeprefix("pandoc ")


def checked_oracle(program: str | None) -> str:
    """Checks that `program` is the declared oracle and returns its version line.

    Raises `SystemExit` with the reason when the program is missing, is
    Weavon, or has a version or SHA-256 other than the declared one.
    """
    if not program:
        raise SystemExit("Give the Pandoc oracle program or set WEAVON_ORACLE_PANDOC.")
    result = subprocess.run(
        [program, "--version"],
        capture_output=True,
        text=True,
        env={**os.environ, "GHCRTS": "-M3g"},
        check=False,
    )
    # Weavon prints a line `Weavon VERSION (compatible with Pandoc ...)`. Other
    # lines of Pandoc can hold a path that contains the name.
    if any(line.lower().startswith("weavon ") for line in result.stdout.splitlines()):
        raise SystemExit(f"{program} is Weavon, not Pandoc.")
    version = result.stdout.splitlines()[0] if result.stdout else ""
    digest = hashlib.sha256(pathlib.Path(program).read_bytes()).hexdigest()
    want = declared()
    if version != want["version"] or digest != want["sha256"]:
        raise SystemExit(
            f"{program} is {version!r} with SHA-256 {digest}, but "
            f"{DECLARED.relative_to(ROOT)} declares {want['version']!r} with SHA-256 {want['sha256']}."
        )
    return version
