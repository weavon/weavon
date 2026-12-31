### Added

- Record the running binary SHA-256 digest, input and output SHA-256 digests, and checker version in `weavon check --evidence` bundles and `weavon edit --json` receipts, and verify the binary digest on `weavon verify evidence` with an optional `--expected-binary-sha256` override.
- Publish GitHub Artifact Attestations for release archives, packages, and registry distributions with `actions/attest-build-provenance`, and add `scripts/verify_release_download.py` to check both `SHA256SUMS.txt` and `gh attestation verify`.

### Changed

- Keep unimplemented reserved command names out of public help and command redirects, and give each active command in `weavon help all` a specific one-line summary.
