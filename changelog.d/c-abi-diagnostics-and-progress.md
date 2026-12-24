### Added

- Give the warnings of a conversion and an event at the start of each stage through the C ABI, with `weavon_convert_with_diagnostics`. Programs that use the 0.3.2 header need no change.
- Add `weavon.convert_with_diagnostics` to the Python package, on both backends.

### Changed

- On the ctypes backend of the Python package, `progress` now gets the real stages of the conversion.
