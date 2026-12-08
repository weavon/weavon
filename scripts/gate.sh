#!/bin/sh
# Runs the mechanical checks of the merge gate: format, lints, documentation,
# tests and the conformance harness against the baseline.
# The full merge gate in docs/CONTRIBUTING.md also asks for mutation tests,
# coverage, fuzzing, benchmarks and independent review of major changes.
#
# Usage: scripts/gate.sh                 the checks
#        scripts/gate.sh --update-spec   the checks, and when they pass, write
#                                        spec/baseline.json and spec/capabilities.json
#
# The conformance suite runs one time. Without an option it runs inside
# `cargo test` (crates/weavon-cli/tests/conformance.rs). With --update-spec
# the harness program runs it, because only that program writes the
# baseline and the matrix.
set -eu
cd "$(dirname "$0")/.."

update_spec=false
case "${1:-}" in
  "") ;;
  --update-spec) update_spec=true ;;
  *) echo "usage: scripts/gate.sh [--update-spec]" >&2; exit 2 ;;
esac

step() {
  echo "gate: $1 ($(date -u +%H:%M:%S) UTC)"
}

if ! command -v python3 >/dev/null 2>&1; then
  echo "gate: Python 3.11 or later is required, and python3 is not on PATH" >&2
  exit 1
fi
if ! python3 -c 'import sys; sys.exit(0 if sys.version_info >= (3, 11) else 1)'; then
  python_version="$(python3 -c 'import sys; print("%d.%d" % sys.version_info[:2])')"
  echo "gate: Python 3.11 or later is required (found Python $python_version)" >&2
  exit 1
fi

step "format"
cargo fmt --all -- --check
step "lints"
cargo clippy --workspace --all-targets --quiet -- -D warnings
step "documentation"
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --quiet
target_dir="${CARGO_TARGET_DIR:-target}"
# `cargo test` does not rebuild the staticlib that the C ABI tests link against.
cargo build --quiet -p weavon-c
# The conformance test also checks the local baseline. The harness program does not.
if $update_spec && [ ! -e target/harness/local-baseline.json ]; then
  step "tests without the conformance suite"
  cargo test --workspace --quiet -- --skip each_unit_of_the_baseline_passes
  step "conformance harness, baseline and matrix"
  # `cargo test` built target/debug/weavon. The time limit is the limit of the conformance test.
  cargo build --quiet -p weavon-harness
  "$target_dir/debug/weavon-harness" run --timeout 20 --baseline spec/baseline.json \
    --update-baseline --matrix spec/capabilities.json
else
  step "tests and the conformance suite"
  cargo test --workspace --quiet
  if $update_spec; then
    step "conformance harness, baseline and matrix"
    cargo build --quiet -p weavon-harness
    "$target_dir/debug/weavon-harness" run --timeout 20 --baseline spec/baseline.json \
      --update-baseline --matrix spec/capabilities.json
  fi
fi
step "all mechanical checks passed"
