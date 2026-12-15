### Added

- `weavon-core` adds the `pack` module for the signed packs of ADR 0013. `verify_pack` checks a `.wvpk` pack in the order of rule 5 and reads it through a `ByteSource` in bounded pieces. `PackBuilder` writes a signed pack with the same bytes for the same input.
- `weavon-core` adds `PackIndex::verify_update`. It accepts an `index.json` only with a signature of a root key, refuses an index with a lower `sequence`, and refuses a revoked signing key or pack.
- `weavon-core` adds Ed25519 signatures of RFC 8032 and SHA-512 in safe Rust with no new dependency. The check refuses a non-canonical signature or point and a key or point of small order.
- `weavon-core` adds `install_pack`, the `PackStore` trait, and `FsPackStore`. An install writes the download to a new temporary file that no other install names, checks it, and renames it to `NAME.wvpk`. A second install of the same pack does nothing, and an install after a stop deletes the old `.tmp` files of the pack first. `FsPackStore` refuses a pack folder that is a symbolic link.
- `weavon-core` adds `shared::Sha256Hasher`, a SHA-256 that takes its input in pieces.
