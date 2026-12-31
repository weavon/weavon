### Added

- Record the running binary SHA-256 digest, input and output SHA-256 digests, and checker version in `weavon check --evidence` bundles, `weavon edit --json` and `weavon edit undo --json` receipts, and `spec/proof/eval-office-edits.json` proof receipts, and verify the binary digest on `weavon verify evidence` with an optional `--expected-binary-sha256` override.
- Publish GitHub Artifact Attestations for verified release archives, `SHA256SUMS.txt`, container images, and registry distributions with `actions/attest-build-provenance`, and add `scripts/verify_release_download.py` to check both `SHA256SUMS.txt` and `gh attestation verify --signer-workflow`.

### Changed

- Keep unimplemented reserved command names out of public help and command redirects, and give each active command in `weavon help all` a specific one-line summary.
