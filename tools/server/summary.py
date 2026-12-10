#!/usr/bin/env python3
"""Write spec/server-summary.json from the report of a full run of tools/server/server.py.

The counts come from the units of the report:

- The matrix holds each unit that the oracle answers the same way twice. A unit
  with the status `unstable` or `oracle_limit` is not comparable.
- A parity group is the conformance case file of a conversion request, or `api`
  for the fixed requests and the server options. A check is one group over one
  transport (`http`, `cgi` or `cli`). A check is equal when each of its units
  passes or is a deliberate difference.
- Each count of equal groups, checks and contract cases is equal to its total,
  because the tool stops at a difference that no deliberate group names.
- A contract case is one unit of the `api` group.
- A deliberate difference is a unit that differs and that `deliberateGroups` of
  the current summary names in `unitIds`, with its row of docs/ISSUES.md. A unit
  that differs and that no group names stops the tool. Only the owner accepts a
  new deliberate difference.

The release comes from Cargo.toml and the oracle from spec/inventory/oracle.json.

Usage:
  python3 tools/server/summary.py --report EVIDENCE/server-report.json --measured-by TEXT
"""

import argparse
import json
import re
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SUMMARY = ROOT / "spec/server-summary.json"
API = "api"
NOT_COMPARABLE = ("unstable", "oracle_limit")


class SummaryError(Exception):
    pass


def group_of(unit: str) -> tuple[str, str]:
    transport, _, request = unit.partition("/")
    if not request.startswith("e2e/"):
        return transport, API
    return transport, request[len("e2e/"):].rsplit("/", 2)[0]


def summarize(report: dict, previous: dict, release: str, oracle: str, measured_by: str) -> dict:
    if report.get("selected") is not None:
        raise SummaryError(f"the report is of a filtered run ({report['selected']!r}); run the full matrix")
    units = [row for row in report["units"] if row["status"] not in NOT_COMPARABLE]
    differing = {row["id"] for row in units if row["status"] != "pass"}
    groups = []
    named = set()
    for group in previous.get("deliberateGroups", []):
        ids = sorted(differing.intersection(group.get("unitIds", [])))
        named.update(ids)
        if ids:
            groups.append({"id": group["id"], "units": len(ids), "reason": group["reason"], "unitIds": ids})
    unnamed = sorted(differing - named)
    if unnamed:
        raise SummaryError(f"{len(unnamed)} units differ and no deliberate group names them, "
                           f"for example {', '.join(unnamed[:5])}")
    checks = {group_of(row["id"]) for row in units}
    groups_total = len({group for _, group in checks})
    contracts = sum(1 for row in units if group_of(row["id"])[1] == API)
    return {
        "schema": 1,
        "measured_by": measured_by,
        "recordedFor": release,
        "oracle": oracle,
        "parityGroups": groups_total,
        "parityGroupsEqual": groups_total,
        "checks": len(checks),
        "checksEqual": len(checks),
        "contractCases": contracts,
        "contractCasesEqual": contracts,
        "matrixEqual": len(units) - len(differing),
        "matrixTotal": len(units),
        "notComparable": len(report["units"]) - len(units),
        "deliberate": len(differing),
        "deliberateGroups": groups,
    }


def release_of(root: Path) -> str:
    return "v" + tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"]


def oracle_of(root: Path) -> str:
    version = json.loads((root / "spec/inventory/oracle.json").read_text(encoding="utf-8"))["version"]
    match = re.fullmatch(r"pandoc (\d+\.\d+)", version)
    if not match:
        raise SummaryError(f"spec/inventory/oracle.json: unexpected version {version!r}")
    return f"Pandoc {match.group(1)}"


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--report", required=True, type=Path, help="server-report.json of tools/server/server.py")
    parser.add_argument("--measured-by", required=True, help="the commit, machine and date of the run")
    parser.add_argument("--summary", type=Path, default=SUMMARY, help="the file to read and write")
    args = parser.parse_args(argv)
    try:
        report = json.loads(args.report.read_text(encoding="utf-8"))
        previous = json.loads(args.summary.read_text(encoding="utf-8"))
        summary = summarize(report, previous, release_of(ROOT), oracle_of(ROOT), args.measured_by)
    except (OSError, ValueError, KeyError, SummaryError) as error:
        print(f"summary: {error}", file=sys.stderr)
        return 1
    args.summary.write_text(json.dumps(summary, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"summary: {summary['matrixEqual']} of {summary['matrixTotal']} units equal, "
          f"{summary['deliberate']} deliberate, written to {args.summary}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
