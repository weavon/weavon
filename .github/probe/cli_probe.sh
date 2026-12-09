#!/usr/bin/env bash
# Runs each deep input through each weavon binary. Temporary.
set -u
python .github/probe/depth_inputs.py depth
for exe in "$@"; do
  echo "== $exe"
  for f in depth/*; do
    fmt=${f##*.}
    timeout 300 "$exe" -f "$fmt" -t native "$f" > out.native 2> err.txt
    rc=$?
    printf '%-40s exit %-12s %s\n' "$(basename "$f")" "$rc" "$(tail -c 160 err.txt | tr '\n' ' ')"
  done
done
