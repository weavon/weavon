### Added

- `weavon check FILE --signatures` checks each signature of a PDF file, its certificate, and each change after the signature. `--trust FILE` names the certificates that you trust.
- `weavon pdf sign FILE --key KEY --cert FILE` signs a PDF file with a P-384 or an Ed25519 key. A P-256 key needs `--allow-p256`.
