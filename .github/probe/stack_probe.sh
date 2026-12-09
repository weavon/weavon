#!/usr/bin/env bash
# Temporary Windows probe: the changed test targets of fix/windows-tests.
set -u
run() { echo "== cargo test $*"; cargo test "$@" 2>&1 | grep -E "^test result:|FAILED|panicked|overflowed|skipped|left:|right:" | head -40; }
run -p weavon-latex-reader --lib
run -p weavon-core --lib
run -p weavon-lua --test replay
cargo build -q -p weavon-cli
run -p weavon-cli --test resources
