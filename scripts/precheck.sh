#!/bin/sh
# The Python steps run with the oldest Python 3.11 or later on the PATH.
# WEAVON_PYTHON names a different interpreter.
set -eu

python_candidates() {
  seen=""
  for name in python3.11 python3.12 python3.13 python3.14 python3.15 python3.16 python3.17 python3.18 python3; do
    path="$(command -v "$name" 2>/dev/null)" || continue
    version="$("$path" -c 'import sys; print(100 * sys.version_info[0] + sys.version_info[1])' 2>/dev/null)" || continue
    [ "$version" -ge 311 ] || continue
    case " $seen " in *" $version "*) continue ;; esac
    seen="$seen $version"
    echo "$version $path"
  done
}

if [ -n "${WEAVON_PYTHON:-}" ]; then
  echo "precheck: WEAVON_PYTHON names the Python, $WEAVON_PYTHON"
else
  candidates="$(python_candidates | sort -n)"
  if [ -z "$candidates" ]; then
    echo "precheck: found no Python 3.11 or later on the PATH. Set WEAVON_PYTHON." >&2
    exit 1
  fi
  oldest="$(printf '%s\n' "$candidates" | head -n 1)"
  version="${oldest%% *}"
  WEAVON_PYTHON="${oldest#* }"
  export WEAVON_PYTHON
  label="Python $((version / 100)).$((version % 100))"
  case "$candidates" in
    *"
"*) echo "precheck: the Python is the oldest of several, $label at $WEAVON_PYTHON" ;;
    *) echo "precheck: only one Python 3.11 or later exists, $label at $WEAVON_PYTHON" ;;
  esac
fi
exec "$(dirname "$0")/gate.sh" --profile precheck --keep-going "$@"
