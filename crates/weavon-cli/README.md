# weavon-cli

Single-binary Rust replacement for <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> with an embedded PDF engine,
Lua 5.4 filters, and <!-- fact:highlight_languages -->195<!-- /fact --> syntax highlight languages.

- [Website](https://weavon.org/)
- [Install guide](https://weavon.org/install.html)
- [Repository](https://github.com/weavon/weavon)
- [Native features](https://github.com/weavon/weavon/blob/main/docs/NATIVE_FEATURES.md)
- [Integrations](https://github.com/weavon/weavon/blob/main/docs/INTEGRATIONS.md)
- [Known differences](https://github.com/weavon/weavon/blob/main/docs/ISSUES.md)
- [Changelog](https://github.com/weavon/weavon/blob/main/CHANGELOG.md)

## Install

```sh
cargo install weavon-cli
```

Prebuilt release binaries are also available via `cargo binstall weavon-cli` or
from the [GitHub Releases](https://github.com/weavon/weavon/releases) page.

## Usage

```sh
weavon notes.md -o notes.html
weavon notes.md -o notes.docx
weavon notes.md -o notes.pdf
```

Run as `weavon` for native mode (embedded PDF without TeX, project builds,
books, RAG chunking, diff, redact, merge, lint, and MCP/HTTP server), or pass
`--compat=pandoc` (or invoke the binary through a `pandoc` symlink) for
<!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> compatibility mode.

## License

Dual-licensed under [MIT](https://github.com/weavon/weavon/blob/main/LICENSE-MIT)
or [Apache-2.0](https://github.com/weavon/weavon/blob/main/LICENSE-APACHE).
See [THIRD_PARTY_NOTICES.md](https://github.com/weavon/weavon/blob/main/THIRD_PARTY_NOTICES.md)
for third-party attributions.
