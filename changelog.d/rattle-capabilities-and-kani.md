### Fixed

- The C library checks the length of an input before it uses the buffer. A length above the limit gives `WEAVON_ERR_INVALID_ARG`.
