### Fixed

- The C library returns `WEAVON_ERR_INVALID_ARG` when a `_reserved` byte of `WeavonConvertOptions` is not 0. `weavon_convert_ex` and `weavon_convert_with_reference_doc` ignored these bytes before.
