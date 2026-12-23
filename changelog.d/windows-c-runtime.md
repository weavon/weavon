### Fixed

- The Windows program starts on a system that does not have the Visual C++ runtime (`VCRUNTIME140.dll`).

### Changed

- The Windows program loads the Windows network library at its first network call, not at each start.
