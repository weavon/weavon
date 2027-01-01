# Security policy

## Report a vulnerability

Report a vulnerability through
[GitHub private vulnerability reporting](https://github.com/weavon/weavon/security/advisories/new).
Include the Weavon version, the operating system, the affected command or
API, and the steps that reproduce the problem. Remove credentials and private
data from attachments. Keep the report private while the maintainers assess
it.

## Commands in comments

The maintainers never ask you to run a remote script from an issue, a pull
request, or a discussion. Do not run a command from a comment that downloads
and runs code, for example `irm URL | iex` or `curl URL | sh`. Install Weavon
only with the commands in the [Quick install](README.md#quick-install)
section of the README.

The workflow `.github/workflows/community-safety-guard.yml` deletes such a
comment when the author is new to the project. The workflow cannot find each
harmful comment. If you see one, use **Report content** in the menu of the
comment. If you ran such a command, disconnect the computer from the network,
scan it for malware, and change your passwords from a different computer.

## Response times

The response times below start when GitHub delivers your private report.
They count calendar days.

| Step                                                | Time    |
|-----------------------------------------------------|---------|
| Confirm that the report arrived                     | 3 days  |
| Send a first assessment with the severity           | 7 days  |
| Release a correction for a critical or high finding | 30 days |
| Release a correction for a medium or low finding    | 90 days |

The [contributing guide](docs/CONTRIBUTING.md#quality-bar-and-merge-gate)
defines each severity level. If the maintainers need more time, they tell
you why and give you a new date. They publish a GitHub security advisory
when the corrected release is available. Tell them in your report if you
want your name in the advisory.

## Security boundaries

Weavon treats document input as untrusted. Conversion limits bound nesting,
table size, input size and archive expansion, and the server uses
`Limits::restricted()` for stricter limits on network input.

The `--sandbox` option restricts file and network access during conversion.
In native mode, `--sandbox` refuses external non-Wasm JSON filters and
external `wasmtime` fallback while keeping in-process `.wasm` filters and
sandboxed Lua filters available. In `--compat=pandoc`, filters run outside
the sandbox to match <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
External PDF engines and native external filters outside `--sandbox` still
run external programs, so use only filters and engines that you trust. For a
public service, also isolate Weavon at the operating system level, for
example in a container.

In native mode, external filters run with a scrubbed environment that keeps
only standard system and POSIX locale variables (`LC_ALL`, `LC_CTYPE`, and
other standard POSIX `LC_*` names). Variables such as `PYTHONPATH` are cleared
in native mode and preserved in `--compat=pandoc`. Native filters also require
a `#!` shebang on executable scripts, search `PATH` without checking a bare
name in the current working directory first, and cap retained standard error
at one mebibyte while draining excess output so chatty filters complete.
Native template partials reject `..` traversal, absolute paths, and symbolic
links outside the template directory. Inline SVG expansion (`.inline-svg`)
falls back to a passive base64 `<img>` element whenever an SVG uses disallowed
elements, malformed attribute names, event handlers, active URL schemes,
unbalanced tags, declarations, processing instructions, unsafe `<style>` or
comment content, or fails a post-render reparse check.

Generated HTML can contain scripts, event attributes and active URLs from the
input. Sanitize the HTML before you serve it to other users, or show it in an
isolated origin. A public conversion API needs request limits and a policy for
the conversion options that clients can use.

The workspace crates of Weavon forbid Rust `unsafe` code, except `weavon-lua`,
`weavon-c`, `weavon-wasm` and `weavon-alloc`. The `weavon-lua` crate permits
it at the audited Lua C foreign function interface, and ADRs 11 and 19 in the
[architecture decisions](docs/ADR.md) describe that interface. The C ABI
crate, `weavon-c`, permits audited `unsafe` code only where it reads and
writes C pointers, and `weavon-wasm` permits audited `unsafe` code only at its
linear-memory ABI boundary (ADR 29). `weavon-alloc` permits it only where it
serves an allocation request from the system allocator or from its arena
(ADR 40), where `weavon selftest` calls the C code of the program for Apple
silicon that finds macOS functions at their first call (ADR 48), and where it
calls the two macOS functions that read an access control list through an open
folder (ADR 39).

The Node.js addon in `bindings/node/native` is a separate Cargo project
outside the workspace, so the workspace lints do not apply to it. Its bridge
to the Node-API interface uses `unsafe` Rust. Third-party crates can also
contain `unsafe` code, and `weavon-lua` compiles the C source of Lua 5.4.8
and LPeg 1.1.0. The release gate checks the third-party crates of the
workspace for known advisories with `cargo deny` and `cargo audit`.

In native mode, Weavon looks for a `weavon.yaml` or `.weavon.yaml` file in
the input folder and then in the parent folders. Weavon uses only the pure
data settings of a file that it finds, until you run `weavon trust`. Each
other setting needs trust, for example a filter or a PDF engine program.
`--config PATH` loads the file that you name and trusts it for that run only.
`--no-config` ignores project files, and `--sandbox` ignores `weavon.yaml`.
The
[project configuration](docs/NATIVE_FEATURES.md#project-configuration-with-weavonyaml)
and [trust boundary](docs/NATIVE_FEATURES.md#trust-boundary-and-weavon-trust)
sections give the full rules.

## Resource limits for shared services

[ADR 30](docs/ADR.md#adr-30-sandboxed-lua-virtual-filesystem-and-multi-tenant-resource-caps)
defines the multi-tenant security boundaries for services, edge workers, and
browser WebAssembly tabs.

- Route Lua 5.4 and `lpeg` file, media, and operating system operations
  (`io.open`, `io.lines`, `mediabag`, `os`, `package`) through the `Host`
  virtual filesystem, with host file and network access denied by default.
- Enforce configurable Lua CPU instruction caps and allocator memory limits
  for each conversion in the native CLI and for optional Lua filters in the
  native server.
- Enforce bounded step limits on LaTeX macro expansion (`Limits::max_macro_expansions`)
  and filter loops so that hostile macros cannot loop without end.

## Check a download

To check an archive that you downloaded, run the command in the
[Quick install](README.md#quick-install) section of the README. The command
compares the archive with `SHA256SUMS.txt` from the same release. A match
confirms that the archive has the listed checksum. It cannot identify the
publisher. Someone who can replace the archive can also replace
`SHA256SUMS.txt`.
