# Security policy

## Report a vulnerability

Report a vulnerability through
[GitHub private vulnerability reporting](https://github.com/weavon/weavon/security/advisories/new).
Include the Weavon version, the operating system, the affected command or
API, and the steps that reproduce the problem. Remove credentials and private
data from attachments. Keep the report private while the maintainers assess
it.

## Security boundaries

Weavon treats document input as untrusted. Conversion limits bound nesting,
table size, input size and archive expansion, and the server uses
`Limits::restricted()` for stricter limits on network input.

The `--sandbox` option restricts file and network access during conversion.
Filters and external PDF engines can run outside that boundary, so use only
filters and engines that you trust. For a public service, also isolate
Weavon at the operating system level, for example in a container.

Generated HTML can contain scripts, event attributes and active URLs from the
input. Sanitize the HTML before you serve it to other users, or show it in an
isolated origin. A public conversion API needs request limits and a policy for
the conversion options that clients can use.

Weavon forbids Rust `unsafe` code outside three crates. The `weavon-lua` crate
permits it at the audited Lua C foreign function interface, and ADRs 11 and 19
in the [architecture decisions](docs/ADR.md) describe that interface. The C
ABI crate, `weavon-c`, permits audited `unsafe` code only where it reads and
writes C pointers, and `weavon-wasm` permits audited `unsafe` code only at its
linear-memory ABI boundary (ADR 29).

## Multi-tenant hardening

[ADR 30](docs/ADR.md#adr-30-sandboxed-lua-virtual-filesystem-and-multi-tenant-resource-caps)
defines the multi-tenant security boundaries for services, edge workers, and
browser WebAssembly tabs.

- Route Lua 5.4 and `lpeg` file, media, and operating system operations
  (`io.open`, `io.lines`, `mediabag`, `os`, `package`) through the `Host`
  virtual filesystem, with host file and network access denied by default.
- Enforce configurable Lua CPU instruction caps and allocator memory limits
  for each conversion (active in native CLI and opt-in native server Lua
  filters as of v0.2.0).
- Enforce bounded step limits on LaTeX macro expansion (`Limits::max_macro_expansions`)
  and filter loops so that hostile macros cannot loop without end.
