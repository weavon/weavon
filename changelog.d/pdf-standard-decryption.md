### Added

- Read encrypted PDF files that use the standard security handler, with RC4, AES-128, or AES-256 encryption. A file with only an owner password opens with no password. The native options `--password` and `--password-env` give a user password or an owner password. A missing or wrong password stops the conversion with exit code 64, and the message does not show the password. `--compat=pandoc` refuses both options, as Pandoc does.
