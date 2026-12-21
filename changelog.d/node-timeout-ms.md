### Added

- The async functions of the Node.js package (`convertAsync`, `chunkAsync`, `diffAsync`, `inspectAsync`, `extractAsync` and `checkAsync`) accept `timeoutMs` and reject with `ResultCode.TIMEOUT` when the call passes the limit.

### Fixed

- The Node.js package gives a plain `WeavonError` for a missing input, an input of the wrong type, or a missing `to` format on both backends. A sync function refuses `timeoutMs`, and the native addon no longer ignores it.
- The error for an unknown `compat` value in the Node.js package lists each value that the TypeScript types accept.
