## Summary

Briefly describe what this pull request changes and why.

## Checklist

- [ ] Tests pass (`cargo test --workspace --locked` or the relevant crate tests)
- [ ] Formatting and lints pass (`cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`)
- [ ] Licence scan passes with zero hits (`python3 -I tools/measure/licence_scan.py scan`). Only maintainers run this scan. External contributors can skip it.
- [ ] Documentation and `CHANGELOG.md` are updated when the change is user-facing
