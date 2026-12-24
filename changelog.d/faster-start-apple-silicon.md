### Added

- `weavon selftest` checks that macOS has each system function that the program for Apple silicon finds at its first call. `weavon --json selftest` prints the result as JSON, and `weavon help selftest` describes the command.

### Changed

- The program for Apple silicon starts faster. It finds most macOS functions at their first call and not at its start.
