### Added

- `weavon-archive` adds the `cfb` module, a bounded random-access reader for Compound File Binary files such as `.doc`, `.xls`, `.ppt`, and `.msg`. It finds each loop in a sector chain and enforces the limits of `CfbLimits`.
- `weavon-archive` adds the `message` module, a bounded parser for Internet messages and their MIME parts. It decodes encoded words, RFC 2231 parameters, base64, and quoted-printable, parses nested messages, and enforces the limits of `MessageLimits`.
