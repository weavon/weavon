#!/bin/sh
# Builds one fuzz target of a crate and runs it for a fixed time.
#
# Usage: scripts/fuzz.sh CRATE_DIR TARGET [SECONDS]
# Example: scripts/fuzz.sh crates/weavon-ast json_read 900
#
# The corpus stays in memory. The files in CRATE_DIR/fuzz/seeds/TARGET/ are
# the start inputs. A crash input is saved in CRATE_DIR/fuzz/artifacts/TARGET/.
# The input length limit of TARGET is in scripts/fuzz-max-len.tsv. A target
# that has no row there runs with the default limit of libFuzzer.
# The script needs cargo-fuzz and a nightly toolchain. FUZZ_TOOLCHAIN names the
# toolchain, for example nightly-2026-11-08. The default is nightly.
set -eu
script_dir="$(cd "$(dirname "$0")" && pwd)"
crate_dir="$1"
target="$2"
seconds="${3:-900}"
toolchain="${FUZZ_TOOLCHAIN:-nightly}"
max_len="$(awk -F '\t' -v target="$target" '$1 == target { print $2 }' "$script_dir/fuzz-max-len.tsv")"
cd "$crate_dir"

cargo +"$toolchain" fuzz build "$target"
triple="$(rustc +"$toolchain" -vV | sed -n 's/^host: //p')"
binary="fuzz/target/$triple/release/$target"
mkdir -p "fuzz/artifacts/$target"

seeds=""
if [ -d "fuzz/seeds/$target" ]; then
  seeds="$(find "fuzz/seeds/$target" -type f ! -name '._*' | sort | paste -sd, -)"
fi

set -- "-max_total_time=$seconds" "-artifact_prefix=fuzz/artifacts/$target/" \
  -rss_limit_mb=2048 -timeout=25 -print_final_stats=1
if [ -n "$max_len" ]; then
  set -- "$@" "-max_len=$max_len"
fi
if [ -n "$seeds" ]; then
  set -- "$@" "-seed_inputs=$seeds"
fi
exec "$binary" "$@"
