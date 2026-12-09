#!/usr/bin/env bash
# Temporary Windows probe: the resource replay.
set -u
cargo build -q -p weavon-cli
echo "== cargo test -p weavon-cli --test resources"
cargo test -p weavon-cli --test resources 2>&1 | grep -E "^test |^test result:|FAILED|panicked|left:|right:|differ|^  " | head -80
