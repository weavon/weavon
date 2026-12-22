#!/usr/bin/env python3
"""Proves that a change keeps the behaviour of Weavon.

    scripts/same-behaviour.sh BASE HEAD [--parts LIST] [--crates LIST]

BASE and HEAD are Git references. LIST is comma-separated. The kit builds each
commit in a temporary worktree and compares the two builds. The parts are
`tests`, `conformance`, `bytes`, `native`, `api`, `size` and `speed`. The
default is all parts. `--crates` limits `tests` and `api`. See
tools/same_behaviour/README.md.

The last line is `same-behaviour: 0 differences` and the exit code is 0 when
the sides are the same. Else the kit lists the differences and the exit code is
1. The exit code is 2 when a part cannot run.

The kit keeps one worktree for each side in $SAME_BEHAVIOUR_DIR (default
~/.cache/weavon-same-behaviour) and the build output in $SAME_BEHAVIOUR_TARGET
(default $TMPDIR/same-behaviour-target) for the next run. It deletes the
files of each run when the run ends. `scripts/same-behaviour.sh --clean`
deletes the worktrees and the build output.
"""

import argparse
import sys
import time

import part_api
import part_bytes
import part_conformance
import part_native
import part_size
import part_speed
import part_tests
from sides import (
    REPO,
    TARGET_LIMIT_BYTES,
    KitError,
    checkouts,
    clean,
    disk_usage,
    end_children_with_the_kit,
    kit_folder,
    target_folder,
)

PARTS = {part.NAME: part for part in (part_tests, part_conformance, part_bytes, part_native, part_api, part_size, part_speed)}


def names(text):
    return [name for name in text.split(",") if name]


def main(argv=None, parts=PARTS, repo=REPO, folder=None, target=None, target_limit=TARGET_LIMIT_BYTES):
    argv = sys.argv[1:] if argv is None else argv
    folder, target = folder or kit_folder(), target or target_folder()
    if argv == ["--clean"]:
        clean(folder, target, repo)
        return 0
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0], prog="same-behaviour.sh")
    parser.add_argument("base", help="the Git reference of the commit before the change")
    parser.add_argument("head", help="the Git reference of the commit after the change")
    parser.add_argument("--parts", type=names, default=list(parts), help=f"parts to run, from {', '.join(parts)}")
    parser.add_argument("--crates", type=names, default=[], help="limit the parts `tests` and `api` to these crates")
    args = parser.parse_args(argv)
    unknown = [name for name in args.parts if name not in parts]
    if unknown:
        parser.error(f"unknown part: {', '.join(unknown)}")
    differences = []
    try:
        with end_children_with_the_kit(), checkouts(args.base, args.head, repo, folder, target, target_limit) as sides:
            for name in args.parts:
                started = time.monotonic()
                found = parts[name].run(sides, args.crates)
                differences += found
                print(f"{name}: {len(found)} differences in {time.monotonic() - started:.0f} s", file=sys.stderr)
    except KitError as error:
        print(f"same-behaviour: error: {error}", file=sys.stderr)
        return 2
    finally:
        gib = [disk_usage(path) / 2**30 for path in (folder, target)]
        print(
            f"same-behaviour: {folder} uses {gib[0]:.2f} GiB and {target} uses {gib[1]:.2f} GiB. "
            "The run folder is deleted.",
            file=sys.stderr,
        )
    for text in differences:
        print(text)
    print(f"same-behaviour: {len(differences)} {'difference' if len(differences) == 1 else 'differences'}")
    return 1 if differences else 0


if __name__ == "__main__":
    sys.exit(main())
