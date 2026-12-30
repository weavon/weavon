"""Check each change against today's budgets and the prospective 0.4.0 ceilings.

    check_v040_ledger.py --measurements DIR [--budgets FILE] [--json]

Put the size_compare.py reports in DIR/default/TARGET.json and DIR/next/TARGET.json.
Use the same base and candidate commits for every target. The Markdown table
and JSON report give exact byte counts. Cut is the reduction needed to pass
both the size and growth limits. Lower budget is a separate change to the
spec after a large saving. The Linux and Windows stretch goal is advisory.

Exit codes are 0 for pass, 1 for a missed limit and 2 for incomplete or invalid input.
"""

import argparse
import json
import re
import sys
from dataclasses import asdict, dataclass
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import size_ledger
from check_companion_exclusion import unique_keys

CAPS = {
    "aarch64-apple-darwin": 9_999_999,
    "x86_64-apple-darwin": 15_499_999,
    "aarch64-unknown-linux-gnu": 12_223_248,
    "aarch64-unknown-linux-musl": 12_070_496,
    "x86_64-unknown-linux-gnu": 14_399_999,
    "x86_64-unknown-linux-musl": 15_399_999,
    "x86_64-pc-windows-msvc": 15_999_999,
}
STRETCH_GOAL = 9_000_000


@dataclass(frozen=True)
class Row:
    target: str
    features: str
    base: int
    candidate: int
    growth: int
    growth_limit: int
    budget: int
    budget_cut_bytes: int
    cap: int
    cut_bytes: int
    stretch_cut_bytes: int | None
    failures: list[str]


def assess(budgets: size_ledger.Budgets, features: str, record: size_ledger.Measurement) -> Row:
    target, base, child = record.target, record.base, record.candidate
    limits = budgets.targets[target]
    budget = limits.budget[features]
    goal_cap = min(limits.goal - 1, CAPS[target])
    cap = min(budget, goal_cap)
    growth = child - base
    allowed = min(budgets.growth_limit, budget - base)
    budget_cut = max(0, budget - child - budgets.growth_limit) if -growth > budgets.growth_limit else 0
    failures = []
    if child > budget:
        failures.append("budget")
    if growth > allowed:
        failures.append("growth")
    if budget_cut:
        failures.append("lower budget")
    if child > goal_cap:
        failures.append("0.4.0 cap")
    return Row(
        target, features, base, child, growth, allowed, budget, budget_cut, cap,
        max(0, child - cap, growth - allowed),
        None if "-apple-" in target else max(0, child - STRETCH_GOAL + 1),
        failures,
    )


def read_json(path: Path) -> dict:
    try:
        return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_keys)
    except ValueError as error:
        raise ValueError(f"{path} {error}") from None


def read_side(side: dict, features: str, path: Path) -> tuple[str, int]:
    if side["features"] != features:
        raise ValueError(f"{path} expected {features}, found {side['features']!r}")
    commit, size = side["commit"], side["bytes"]
    if not isinstance(commit, str) or not re.fullmatch("[0-9a-f]{40}", commit):
        raise ValueError(f"{path} needs a full commit ID")
    if type(size) is not int or size <= 0:
        raise ValueError(f"{path} needs a positive integer byte count")
    return commit, size


def check(folder: Path, spec: Path) -> dict:
    budgets = size_ledger.parse_budgets(read_json(spec))
    if budgets.targets.keys() != CAPS.keys():
        raise ValueError(f"{spec} target mismatch {sorted(budgets.targets.keys() ^ CAPS.keys())}")
    if budgets.growth_limit > 16_000 or budgets.goal_from > (0, 4, 0):
        raise ValueError(f"{spec} raises the growth limit or postpones the goal")
    rows = []
    commits = None
    for features in size_ledger.FEATURE_SETS:
        directory = folder / features
        targets = {p.stem for p in directory.glob("*.json")}
        if targets != CAPS.keys():
            raise ValueError(f"{directory} target mismatch {sorted(targets ^ CAPS.keys())}")
        for target in CAPS:
            path = directory / f"{target}.json"
            data = read_json(path)
            if data["target"] != target:
                raise ValueError(f"{path} names a different target")
            parent, base = read_side(data["base"], features, path)
            head, child = read_side(data["candidate"], features, path)
            if commits is None:
                commits = parent, head
            elif commits != (parent, head):
                raise ValueError(f"{path} compares different commits")
            rows.append(assess(budgets, features, size_ledger.Measurement(target, base, child)))
    return {
        "base": commits[0],
        "candidate": commits[1],
        "stretch_goal_exclusive": STRETCH_GOAL,
        "ok": not any(row.failures for row in rows),
        "rows": [asdict(row) for row in rows],
    }


def markdown(report: dict) -> str:
    lines = [
        f"Bytes for `{report['base']}` to `{report['candidate']}`.",
        "",
        "| Target | Features | Base | Candidate | Growth | Allowed | Budget | Lower budget | Cap | Cut | "
        "Stretch cut | Result |",
        "|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|",
    ]
    for row in report["rows"]:
        stretch = row["stretch_cut_bytes"]
        result = "FAIL " + ", ".join(row["failures"]) if row["failures"] else "PASS"
        lines.append(
            "| {target} | {features} | {base} | {candidate} | {growth:+} | {growth_limit} | {budget} | "
            "{budget_cut_bytes} | {cap} | {cut_bytes} | ".format(**row)
            + f"{stretch if stretch is not None else 'n/a'} | {result} |"
        )
    lines.extend(["", f"The advisory stretch goal for Linux and Windows is below {STRETCH_GOAL} bytes."])
    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--measurements", type=Path, required=True)
    parser.add_argument("--budgets", type=Path, default=size_ledger.ROOT / size_ledger.BUDGETS)
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    try:
        report = check(args.measurements, args.budgets)
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(f"Invalid input {error}", file=sys.stderr)
        return 2
    print(json.dumps(report, indent=2, sort_keys=True) if args.json else markdown(report))
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
