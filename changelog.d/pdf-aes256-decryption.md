### Added

- Read encrypted PDF files that use the AES-256 encryption of revisions 5 and 6 of the standard security handler. The options `--password` and `--password-env` give a user password or an owner password, as for the earlier revisions. A file whose `/Perms` value does not agree with its encryption dictionary stops the conversion with exit code 64.
