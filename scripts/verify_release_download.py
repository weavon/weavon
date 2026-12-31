#!/usr/bin/env python3
"""Verify a downloaded Weavon release archive against SHA256SUMS.txt and GitHub build attestations.

Usage:
  python3 -B scripts/verify_release_download.py ARCHIVE [--checksums SHA256SUMS.txt] [--repo weavon/weavon] [--signer-workflow REPO/.github/workflows/release.yml]

Checks:
  1. When --checksums is given, verifies the SHA-256 digest of ARCHIVE matches its row in SHA256SUMS.txt.
  2. Runs `gh attestation verify --repo REPO --signer-workflow WORKFLOW -- ARCHIVE` to confirm build provenance from the release workflow.
"""

from __future__ import annotations

import argparse
import shutil
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import release_checksums  # noqa: E402

DEFAULT_REPO = "weavon/weavon"
DEFAULT_RELEASE_WORKFLOW_PATH = ".github/workflows/release.yml"


def default_signer_workflow(repo: str = DEFAULT_REPO) -> str:
    return f"{repo}/{DEFAULT_RELEASE_WORKFLOW_PATH}"


def attestation_command(
    archive: Path,
    repo: str = DEFAULT_REPO,
    signer_workflow: str | None = None,
) -> list[str]:
    """Return the exact `gh attestation verify` command for a downloaded release artifact."""
    workflow = signer_workflow or default_signer_workflow(repo)
    return ["gh", "attestation", "verify", "--repo", repo, "--signer-workflow", workflow, "--", str(archive)]


def verify_checksum(archive: Path, checksums: Path) -> list[str]:
    """Verify `archive` against its row in `checksums` (`SHA256SUMS.txt`)."""
    rows, problems = release_checksums.read_rows(checksums)
    if problems:
        return problems
    expected = rows.get(archive.name)
    if expected is None:
        return [f"{checksums.name} has no row for {archive.name}"]
    actual = release_checksums.digest_of(archive)
    if actual != expected:
        return [f"{checksums.name} gives {expected} for {archive.name}, but the file has {actual}"]
    return []


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("archive", type=Path, help="Downloaded release archive or package to verify")
    parser.add_argument("--checksums", type=Path, help="Path to SHA256SUMS.txt from the same release")
    parser.add_argument("--repo", default=DEFAULT_REPO, help=f"GitHub repository owner/name (default: {DEFAULT_REPO})")
    parser.add_argument(
        "--signer-workflow",
        help="GitHub signer workflow to require (default: <repo>/.github/workflows/release.yml)",
    )
    args = parser.parse_args(argv)

    if not args.archive.is_file():
        print(f"verify_release_download: {args.archive} is not a regular file", file=sys.stderr)
        return 2
    if args.checksums is not None:
        if not args.checksums.is_file():
            print(f"verify_release_download: {args.checksums} is not a regular file", file=sys.stderr)
            return 2
        problems = verify_checksum(args.archive, args.checksums)
        if problems:
            for problem in problems:
                print(f"FAIL {problem}", file=sys.stderr)
            return 1
        print(f"ok checksum: {args.archive.name}")

    if shutil.which("gh") is None:
        print("verify_release_download: install the GitHub CLI (gh) to verify build provenance attestations", file=sys.stderr)
        return 2
    cmd = attestation_command(args.archive, args.repo, args.signer_workflow)
    proc = subprocess.run(cmd, check=False)
    return proc.returncode


if __name__ == "__main__":
    raise SystemExit(main())
