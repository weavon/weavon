### Added

- `weavon-core` adds `pack::UnverifiedPack` for the bytes of a pack file that no check accepted yet. It has no method that reads a file of the pack. `UnverifiedPack::verify` makes the same checks as `verify_pack` and gives a `VerifiedPack`.
