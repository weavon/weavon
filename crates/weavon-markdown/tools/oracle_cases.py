#!/usr/bin/env python3
"""Records reader cases with the oracle for `tests/oracle_cases.rs`.

Each line of `tests/oracle_cases.jsonl` is one case: `issue` (a row of
`docs/ISSUES.md`), `from`, `input`, and the standard output (JSON), the
standard error output and the exit code of the oracle.

Usage (with `WEAVON_ORACLE_PANDOC` set):
  oracle_cases.py add ISSUE FORMAT FILE...   add the text of each file as a case
  oracle_cases.py record                     run the oracle again for all cases
"""
import json
import os
import subprocess
import sys
from pathlib import Path

DATA = Path(__file__).resolve().parents[1] / "tests" / "oracle_cases.jsonl"


def record(case):
    run = subprocess.run(
        [os.environ["WEAVON_ORACLE_PANDOC"], "-f", case["from"], "-t", "json"],
        input=case["input"].encode("utf-8"),
        capture_output=True,
        timeout=60,
    )
    return {
        "issue": case["issue"],
        "from": case["from"],
        "input": case["input"],
        "stdout": run.stdout.decode("utf-8"),
        "stderr": run.stderr.decode("utf-8"),
        "exit": run.returncode,
    }


def main():
    lines = DATA.read_text(encoding="utf-8").splitlines() if DATA.exists() else []
    cases = [json.loads(line) for line in lines]
    match sys.argv[1:]:
        case ["add", issue, source, *files] if files:
            known = {(case["from"], case["input"]) for case in cases}
            for path in files:
                text = Path(path).read_text(encoding="utf-8")
                if (source, text) not in known:
                    known.add((source, text))
                    cases.append(record({"issue": issue, "from": source, "input": text}))
        case ["record"]:
            cases = [record(case) for case in cases]
        case _:
            sys.exit(__doc__)
    DATA.write_text(
        "".join(json.dumps(case, ensure_ascii=False) + "\n" for case in cases), encoding="utf-8"
    )


if __name__ == "__main__":
    main()
