"""Select the Rust jobs for a pull request. Unknown inputs require all jobs."""

import os
import subprocess
from pathlib import PurePosixPath

DOCS_ONLY = {("changelog.d", ".md"), ("site", ".css")}


def needs_rust(paths: list[str]) -> bool:
    if not paths:
        return True
    for path in paths:
        file = PurePosixPath(path)
        if (file.parent.as_posix(), file.suffix) not in DOCS_ONLY:
            return True
    return False


def run_rust_jobs(event: str, base: str, head: str) -> bool:
    if event != "pull_request" or not base or not head:
        return True
    diff = subprocess.run(
        ["git", "diff", "--no-renames", "--name-only", "-z", f"{base}...{head}", "--"],
        stdout=subprocess.PIPE,
    )
    if diff.returncode:
        return True
    return needs_rust(os.fsdecode(diff.stdout).rstrip("\0").split("\0"))


if __name__ == "__main__":
    rust = run_rust_jobs(os.environ["GITHUB_EVENT_NAME"], os.environ["BASE"], os.environ["HEAD_SHA"])
    print(f"rust={str(rust).lower()}")
