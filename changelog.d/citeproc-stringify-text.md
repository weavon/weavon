### Changed

- `weavon_citeproc::output::stringify` is now a re-export of `weavon_core::shared::stringify` and returns `Text` in place of `String`. Call `into_string()` where a `String` is necessary.
