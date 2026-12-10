#!/bin/sh
# Runs the unified Weavon verification gate (`scripts/gate.py`).
# The full merge gate in docs/CONTRIBUTING.md also asks for mutation tests,
# coverage, fuzzing, benchmarks and independent review of major changes.
#
# Usage: scripts/gate.sh                 the local profile checks
#        scripts/gate.sh --update-spec   the checks, then update spec/baseline.json, spec/capabilities.json, the site and the facts
#        scripts/gate.sh --profile NAME  run a specific profile (scripts/gate.sh --list shows each one)
#        scripts/gate.sh --list          list all checks and profiles
#
# WEAVON_PYTHON names the Python interpreter. The default is python3.
set -eu
cd "$(dirname "$0")/.."

python="${WEAVON_PYTHON:-python3}"
if ! command -v "$python" >/dev/null 2>&1; then
  echo "gate: Python 3.11 or later is required, and $python is not on PATH" >&2
  exit 1
fi
if ! "$python" -c 'import sys; sys.exit(0 if sys.version_info >= (3, 11) else 1)'; then
  python_version="$("$python" -c 'import sys; print("%d.%d" % sys.version_info[:2])')"
  echo "gate: Python 3.11 or later is required (found Python $python_version)" >&2
  exit 1
fi

exec "$python" -B scripts/gate.py "$@"
