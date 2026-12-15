### Fixed

- On weavon.org, the homepage release section, its dock label, and its quick-jump entry name the current release. Before, they showed only the minor version. The homepage, the benchmarks page, `llms.txt`, and the README describe the changes in the current release, such as Word to PDF conversion and `weavon setup pandoc`.
- The server parity figures on weavon.org and in `docs/SERVER.md` come from a run of the current release. The site build stops when `spec/server-summary.json` names a release other than the release of `Cargo.toml`.
