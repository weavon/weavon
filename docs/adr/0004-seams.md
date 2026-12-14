# 0004. Seams, the four homes of code

Status. Accepted. Recorded on 2026-12-09, accepted on 2026-12-10. It binds licence rules.

## Context

A new feature can go into the `weavon` program, or it can stay outside the program and connect to it. Each place has a different licence rule and a different size rule. A contributor must know the place before writing code, because a move later changes the build, the licence notices and the release.

## Decision

Code and data of Weavon have four homes. No fifth home is permitted.

### The single binary

Rust code in the workspace crates, compiled into the `weavon` program and the libraries of [0006](0006-crates.md).

- Licence rule. The code is `MIT OR Apache-2.0`. Each dependency has a licence in the `allow` list of [`deny.toml`](../../deny.toml), and the gate check `cargo-deny` enforces the list.
- Reused code and data outside `Cargo.lock`. Some crates hold code that Weavon ports, or data tables that it copies, from permissive works. `cargo-deny` does not see this material, because it is not a dependency. Each such work has a row in [`docs/PRIOR_ART.md`](../PRIOR_ART.md) and in [`THIRD_PARTY_NOTICES.md`](../../THIRD_PARTY_NOTICES.md), its licence text in `third_party/licences/`, and an entry in the `NOTICE.md` file of the crate that holds it. [`docs/PROVENANCE.md`](../PROVENANCE.md) lists the licences.
- Size rule. The stripped `dist` binary of each release target stays within its limits in [`spec/size-budgets.json`](../../spec/size-budgets.json): a budget for each feature set, and a growth limit over the base of each change. [`tools/measure/size_ledger.py`](../../tools/measure/size_ledger.py) checks them. The core browser module of `weavon-wasm` stays within the gzipped size budget of [ADR 32](../ADR.md#adr-32-modular-packaging-wasm-chunking-and-shared-batch-state).

### Data packs

Data files that Weavon reads at run time and does not compile in, for example templates, syntax definitions, fonts and citation styles.

- Licence rule. The manifest of the pack gives an SPDX licence expression and the notice for each file. A file with no known licence grant is refused in each pack. A standard pack accepts the licences of the `deny.toml` list, and `OFL-1.1` and `CC-BY-4.0` for fonts and data. A pack with copyleft files is a separate optional download. It is never on by default, never bundled with a standard pack, and never in the binary.
- Size rule. The loader applies the archive limits of `Context::limits`, which are the total size and the number of entries. It refuses each file larger than the limit of a font pack, `MAX_FONT_PACK_BYTES = 64 << 20` in `crates/weavon-cli/src/subcommands/setup/fonts.rs`, a value in bytes. The loader checks a pinned SHA-256 before it uses a pack. Today the font packs of `weavon setup --fonts` have the size limit and the pinned SHA-256. The manifest and the licence rule are the target. A pack that Weavon distributes has a row in `spec/size-budgets.json` with the same limits as the binary.

### WebAssembly plugin packs

Code compiled to WebAssembly that Weavon runs in its WebAssembly sandbox.

- Signature rule. A pack that Weavon downloads or installs needs a valid signature before it runs. A `.wasm` file that the user names on the command line, for example `--filter f.wasm`, runs in the sandbox with no signature.
- Licence rule. A third-party pack has the licence that its manifest states. An official pack holds no LGPL code. An official pack can hold unchanged MPL-2.0 files from a published release. The pack then holds the MPL-2.0 notice, the licence text and a link to the source, and `weavon help licenses` has a row for those files. A changed MPL-2.0 file is not allowed. The core binary keeps the permissive list of `deny.toml`. [0010](0010-css-licence.md) gives the rules for the CSS crates.
- Size rule. The sandbox applies `WasmFilterLimits`. These limit the module size, the memory, the output size and the fuel (the count of executed instructions). A large table or model goes into a data pack.
  - Today, `Context::limits` caps only the output size, with `max_output_size`. `Limits` has no field for the module size or the memory. Its field `max_filter_steps` does not set the fuel.
  - Target. `Context::limits` caps each of the four limits, so `--sandbox` lowers each of them.

### Typed hooks to outside programs

Weavon starts a different program and exchanges data with it. The `--filter` option, which sends the document tree as Pandoc JSON, is a hook of this kind.

- Licence rule. None. The program runs in its own process.
- Size rule. Weavon caps the size of each message from the program. The cap is the smaller of the output limit of the hook and `Context::limits`, so `--sandbox` gives a lower cap.
  - Today, Weavon starts an external `--filter` program with no cap on its standard output.
  - Target. The cap of this rule applies to each external `--filter` program.
- Time rule. A hook has a deadline only when the user or `--sandbox` sets one. A `--filter` in compat mode has no default timeout.

## Reasons

- Each home has one licence rule. A contributor can check the rule before the code exists.
- The `allow` list of `deny.toml` keeps the binary permissive. Code or data under a different licence goes to a home outside the binary.
- A file with no licence grant cannot be distributed in any package, so a separate pack does not help it.
- A copyleft pack that the user downloads on purpose keeps the default install permissive.
- A size gate on the binary and on each pack stops a feature from making each install larger for each user. The limits of the loader stop a hostile pack before Weavon allocates memory for it.
- A signature check stops a changed or unknown pack that Weavon downloads from running. A file that the user names is the choice of the user, and the sandbox still applies.
- A WebAssembly pack is one linked module. The LGPL requires that a user can link the work again with a changed library, which a single module does not permit.
- A hook runs in a different process. A crash or a licence of that program does not become part of Weavon.
- Pandoc runs a JSON filter with no time limit. A default timeout would stop a slow filter that Pandoc completes, and compat output would differ.

## Rejected options

- **One home for all code.** Each feature would make the binary larger, and each dependency would need a licence in the `allow` list.
- **Native plugins as shared libraries.** A shared library runs with full access to the process. It needs `unsafe` code, which the workspace forbids outside the audited boundary files.
- **A signature for each `.wasm` file, also a local one.** The sandboxed form would be harder to use than a Lua filter, which runs with no signature.
- **LGPL code in an official WebAssembly pack.** A user could not link the module again with a changed library.
- **A fixed total limit for each data pack.** The archive limits of `Context::limits` already bound the total, and the size ledger gives each pack its own gate.
- **A default timeout on hooks.** It would stop slow filters that Pandoc completes.
- **Untyped hooks that exchange free text.** Each side would parse text with no schema, and a change on one side would break the other side with no error.

## Later records

A later record decides the signature algorithm of plugin packs, which keys Weavon trusts, and how a key is replaced or revoked. [0013](0013-pack-signatures.md) proposes these rules.
