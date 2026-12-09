#!/usr/bin/env bash
# Temporary Windows probe.
set -u
echo "== smallest stack per depth, debug"
cargo test -p weavon-latex-reader --test stack_probe -- --ignored --exact probe_stack_per_level --nocapture 2>&1 | grep -E "ROW|error|panicked"
echo "== smallest stack per depth, release"
cargo test --release -p weavon-latex-reader --test stack_probe -- --ignored --exact probe_stack_per_level --nocapture 2>&1 | grep -E "ROW|error|panicked"
echo "== the library test on the 2 MB thread, debug"
cargo test -p weavon-latex-reader --lib -- --test-threads=1 2>&1 | grep -E "^test result:|overflowed|FAILED"
echo "== weavon::convert with default limits on the 1 MB main thread"
for profile in release dev; do
  cargo run -q --profile $profile -p weavon --example main_thread_depth > main.txt 2>&1
  echo "-- $profile exit $?"; tail -30 main.txt
done
