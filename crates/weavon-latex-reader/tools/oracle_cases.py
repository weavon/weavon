#!/usr/bin/env python3
"""Records the Pandoc results of `tests/oracle_cases.jsonl` again.

Usage: WEAVON_ORACLE_PANDOC=/path/to/pandoc oracle_cases.py

Each line of the file is one input with the exit code and the output of
`pandoc -f FROM -t native`. To add a case, add a line with `area`, `from` and
`input`, then run this script. A case with `"native_mode": true` also pins the
output of native mode, which must be equal to the output of Pandoc.
"""

import json
import os
import subprocess
import sys
from pathlib import Path

CASES = Path(__file__).resolve().parent.parent / "tests" / "oracle_cases.jsonl"
SECONDS = 60


def record(pandoc: str, case: dict) -> dict:
    result = subprocess.run(
        [pandoc, "-f", case["from"], "-t", "native"],
        input=case["input"].encode(),
        capture_output=True,
        timeout=SECONDS,
        check=False,
    )
    return case | {
        "exit": result.returncode,
        "stdout": result.stdout.decode(),
        "stderr": result.stderr.decode(),
    }


def main() -> int:
    pandoc = os.environ.get("WEAVON_ORACLE_PANDOC")
    if not pandoc:
        print("oracle_cases: set WEAVON_ORACLE_PANDOC", file=sys.stderr)
        return 2
    cases = [json.loads(line) for line in CASES.read_text(encoding="utf-8").splitlines()]
    lines = [json.dumps(record(pandoc, case), ensure_ascii=False) for case in cases]
    CASES.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"oracle_cases: {len(lines)} cases")
    return 0


if __name__ == "__main__":
    sys.exit(main())
