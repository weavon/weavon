#!/bin/bash
set -euo pipefail

version=$(python3 -c 'import json, sys; print(json.load(sys.stdin)["version"].removeprefix("pandoc "))' < spec/inventory/oracle.json)
url="https://github.com/jgm/pandoc/releases/download/$version/pandoc-$version-linux-amd64.tar.gz"
sha256=b1b952cf00581713d9141f571b1855bc40fc766061ea97e51bba6f48efa0ddac
curl -fsSL -o "$RUNNER_TEMP/pandoc.tar.gz" "$url"
echo "$sha256  $RUNNER_TEMP/pandoc.tar.gz" | sha256sum -c -
tar -xzf "$RUNNER_TEMP/pandoc.tar.gz" -C "$RUNNER_TEMP"
echo "WEAVON_ORACLE_PANDOC=$RUNNER_TEMP/pandoc-$version/bin/pandoc" >> "$GITHUB_ENV"
