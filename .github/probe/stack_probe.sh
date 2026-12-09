#!/usr/bin/env bash
# Temporary Windows stack probe.
set -u
echo "== library tests of weavon-latex-reader, one thread, skip each crashing test"
skips=()
for round in $(seq 1 20); do
  cargo test -q -p weavon-latex-reader --lib -- --test-threads=1 --exact "${skips[@]}" > lib.txt 2>&1
  rc=$?
  if grep -q "^test result:" lib.txt; then
    echo "round $round: the binary ended, exit $rc"
    grep -E "^test result:|FAILED|panicked" lib.txt | head -20
    break
  fi
  last=$(grep -E "^test [^ ]+ \.\.\. " lib.txt | tail -1)
  name=$(printf '%s' "$last" | sed -E 's/^test ([^ ]+) \.\.\. .*/\1/')
  echo "round $round: exit $rc, crash in: $name"
  grep -E "overflowed its stack|0xc00000fd" lib.txt | head -2
  skips+=(--skip "$name")
done
echo "== the same crashing tests in a release build"
for ((i = 1; i < ${#skips[@]}; i += 2)); do
  name=${skips[$i]}
  cargo test -q --release -p weavon-latex-reader --lib -- --exact "$name" > rel.txt 2>&1
  echo "release $name: exit $? $(grep -E '^test result:|overflowed' rel.txt | head -1)"
done
