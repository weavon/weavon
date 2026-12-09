#!/usr/bin/env bash
# Temporary Windows probe.
set -u
echo "== sandbox path forms (debug)"
cargo test -p weavon-core --lib windows_tests -- --test-threads=1 2>&1 | grep -E "^test |panicked|assert|sandbox|result:" | head -80
echo "== smallest stack per depth, debug"
cargo test -p weavon-latex-reader --test stack_probe -- --ignored --exact probe_stack_per_level --nocapture 2>&1 | grep -E "ROW|error|panicked"
echo "== smallest stack per depth, release"
cargo test --release -p weavon-latex-reader --test stack_probe -- --ignored --exact probe_stack_per_level --nocapture 2>&1 | grep -E "ROW|error|panicked"
echo "== stack pointer per counted depth and the frames of one level, debug"
for n in scshape brace proof alltt emph; do
  PROBE_BT=1 PROBE_STACK=67108864 PROBE_LEVELS=8 PROBE_NAME=$n PROBE_FORMAT=latex \
    cargo test -p weavon-latex-reader --test stack_probe -- --exact --ignored --nocapture probe_child > bt.txt 2>&1
  echo "-- $n"; grep PROBE_DEPTH bt.txt | head -8 | tr '\n' ' '; echo
  sed -n '/PROBE_BT_BEGIN/,/PROBE_BT_END/p' bt.txt | grep -E "^ +[0-9]+: " | head -60
done
echo "== weavon::convert with default limits on the 1 MB main thread"
for profile in release dev; do
  cargo run -q --profile $profile -p weavon --example main_thread_depth > main.txt 2>&1
  echo "-- $profile exit $?"; cat main.txt | tail -30
done
