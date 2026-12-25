# 0013. Pack signatures and the plugin interface

Status. Proposed. Recorded on 2026-12-14. It decides the signature algorithm, the trusted keys, and the key change and revocation that the later records of [0004](0004-seams.md) name. The owner must accept it before it binds.

## Context

[0004](0004-seams.md) gives data packs and WebAssembly plugin packs their own homes outside the binary. A pack that Weavon downloads or installs needs a valid signature before Weavon uses it. 0004 does not decide the file format of a pack, the signature algorithm, the keys that Weavon trusts, or how a key is replaced or revoked.

Three more needs come from the planned packs.

- A plugin that reads an archive must read input files of many gigabytes. The filter interface of `weavon-wasm-filter` copies the whole input into the linear memory of the module. A 32-bit WebAssembly module cannot address an input of many gigabytes, and the default memory limit of `WasmFilterLimits` is far smaller.
- An offline OCR engine is native code with a large model. 0004 rejects native plugins as shared libraries. The WebAssembly sandbox runs no SIMD and no threads, and an OCR engine needs both for speed.
- An install can stop in the middle, for example after a crash or a lost connection. A second run of the same install must give the same result.

When this record was written, on 2026-12-14, the font packs of `weavon setup --fonts` on `origin/main` had a pinned SHA-256 and a size limit, and no signature. No other pack existed. `weavon extract --ocr COMMAND` started an OCR program for each page that the PDF reader sent to it. Each rule below was the target.

## Decision

### Pack file

1. A pack is one file with the extension `.wvpk`. All integers are unsigned and little-endian. The table gives each offset and each length as a count of bytes.

   | Offset | Length | Content |
   | --- | --- | --- |
   | 0 | 4 | The magic bytes `WVPK` |
   | 4 | 2 | The format version, `1` |
   | 6 | 4 | `M`, the length of the manifest |
   | 10 | `M` | The manifest, UTF-8 JSON |
   | 10 + `M` | 64 | The Ed25519 signature of the manifest, by rule 4 |
   | 74 + `M` | The rest | The bytes of the files |

2. The manifest has these fields.

   | Field | Content |
   | --- | --- |
   | `name`, `version` | The name of the pack and its version |
   | `kind` | `"data"`, `"wasm"` or `"executable"` |
   | `key_id` | The identifier of the signing key, by rule 6 |
   | `target` | Only for `"executable"`. The operating system and the processor of the program, as a Rust target triple |
   | `files` | One object for each file, with the fields `path`, `offset`, `size`, `sha256`, `licence` and `notice` |

3. `offset` counts bytes from the start of the pack file. Each file lies after the signature and inside the pack file, and no two files overlap. `licence` is an SPDX expression, and the licence rule of 0004 applies to it. `path` is a relative path with no `..` part.
4. The signature is Ed25519 (RFC 8032) over the bytes of the domain tag `weavon-pack-v1` and a zero byte, followed by the bytes of the manifest. The tag stops a signature of a different kind of message from being valid for a pack.
5. Weavon reads a pack in this order. It refuses the pack at the first failure.
   1. Check the magic bytes and the format version. Check `M` against the limits of `Context::limits` before it allocates memory for the manifest.
   2. Check the signature with the key of `key_id`, by rules 6 to 9.
   3. Parse the manifest. Check the count of files and their total size against the archive limits of `Context::limits`.
   4. Check the offset, the size and the SHA-256 of each file.

### Keys and the index

6. The Weavon binary holds a fixed list of root public keys. A root key signs only the index. A signing key signs the packs.
7. The index is the file `index.json` and its signature `index.json.sig`. The signature is Ed25519 over the domain tag `weavon-index-v1`, a zero byte, and the bytes of `index.json`. A root key of rule 6 makes it.
8. The index has these fields.

   | Field | Content |
   | --- | --- |
   | `sequence` | An integer that each new index makes larger |
   | `keys` | Each signing key, with `key_id`, the public key, and the date from which it is valid |
   | `revoked_keys` | The `key_id` of each revoked signing key |
   | `revoked_packs` | The SHA-256 of each revoked pack file |
   | `packs` | Each pack, with `name`, `version`, `kind`, the URL, the size and the SHA-256 of the pack file |

9. Weavon keeps the last index that it accepted. It refuses an index with a lower `sequence`, so an attacker cannot send an earlier index that still trusts a revoked key.
10. A key change adds the new signing key to `keys`. Packs signed with the old key stay valid until the index revokes the old key. A revocation adds a `key_id` to `revoked_keys`, or a pack SHA-256 to `revoked_packs`. Weavon refuses a revoked key and a revoked pack when it installs a pack and when it loads an installed pack.
11. A change of the root keys needs a new release of Weavon.

#### Where the keys and the packs come from

The constant `OFFICIAL_ROOT_KEYS` in `crates/weavon-cli/src/pack_loader.rs` is the list of rule 6. It is empty until the project makes its offline root key. A maintainer then adds the public key as 64 lowercase hexadecimal digits, and `OFFICIAL_PACK_URL` in `crates/weavon-cli/src/subcommands/setup/packs.rs` gets the `https` folder of the index. The release workflow signs packs with a signing key of the index, and never holds the root key.

| Setting | Effect |
| --- | --- |
| `--root-key FILE` of `weavon setup` | Trusts only the root keys in `FILE` |
| `WEAVON_PACK_ROOT_KEY` | Trusts only the root keys in the variable, for an install and for each load |
| `WEAVON_PACK_PATH` | Names the pack folder |
| `WEAVON_PACK_URL` | Names the `https` folder that holds `index.json` |

An empty value or a value that is not a valid Ed25519 public key is an error. No setting stops a signature check. When no root key is trusted, Weavon refuses each pack.

### Install

12. Weavon writes each download to a new file `NAME.wvpk.PID.COUNT.RANDOM.tmp` in the pack folder. The process ID `PID`, the counter `COUNT`, and the random number `RANDOM` make the name unique, so two installs never write to the same file. Weavon checks the download by rule 5 and against the size and the SHA-256 of the index. Then it renames the file to `NAME.wvpk` in one atomic step.
13. An install that finds an installed pack with the same SHA-256 does nothing and succeeds. An install that finds a `.tmp` file from an earlier run deletes it and starts again. So a second run after a stop gives the same result as one run. One run of `weavon setup` checks each pack that it installs before it keeps the index of rule 9 and before any pack gets its name. So a failed run changes no pack and keeps no index.

### Plugin interface

14. A pack of kind `"wasm"` holds one WebAssembly module for the plugin interface `weavon-plugin-1`. The module imports these functions from the module `weavon`.

    | Import | Signature | Effect |
    | --- | --- | --- |
    | `input_size` | `() -> i64` | Gives the size of the input in bytes |
    | `read_at` | `(offset: i64, ptr: i32, len: i32) -> i32` | Copies up to `len` bytes of the input, from `offset`, into linear memory at `ptr`. Gives the count of bytes, or a negative error code |
    | `write` | `(ptr: i32, len: i32) -> i32` | Adds `len` bytes from linear memory to the output. Gives 0, or a negative error code |
    | `remaining_fuel` | `() -> i64` | Gives the fuel that the run can still use, at most `i64::MAX`. A version of Weavon without this function refuses a module that imports it |

15. The module exports `memory` and `weavon_plugin_run() -> i32`. Weavon calls `weavon_plugin_run` once. The result 0 is success.
16. The plugin reads the input in pieces and writes the output while it runs. So its memory does not depend on the size of the input.
17. The sandbox applies the limits of `Context::limits` to the plugin, by 0004. Fuel counts the executed instructions and each byte that `read_at` copies. Memory limits the linear memory. The output limit applies to the total of the `write` calls. A `read_at` call with a larger `len` than the read limit gives an error code, and Weavon reads no byte.
18. The filter interfaces of `weavon-wasm-filter` stay as they are for a `.wasm` file that the user names with `--filter`.

### Executable packs and OCR

19. Offline OCR is a pack of kind `"executable"`. It holds the OCR program and its model files for one `target`.
20. Weavon starts the program of the pack in its own process, as the program of the OCR hook of `weavon extract --ocr`. The OCR hook is a typed hook of 0004, and the size rule and the time rule of typed hooks apply.
21. Weavon never loads an OCR engine as a shared library into its own process.
22. The OCR pack has the name `ocr`, or `ocr-TARGET` with its target. A pack of a different kind cannot use these names. Weavon uses the pack with the target of the computer first, then `ocr`.
23. Weavon unpacks the OCR pack into a new folder before the pack gets its name. The folder holds the files of the pack and `manifest.json`, so a pack cannot hold a file of that name. Before `weavon setup` shows the command of the pack, Weavon refuses a folder with a symbolic link, with a missing, changed, or unexpected entry, or with a file in `bin/` that is not executable.

## Reasons

- One file with the manifest at the start lets Weavon check the signature before it reads the files. The offsets let Weavon read one file with no full scan.
- Ed25519 has small keys and signatures, and its verification has no secret data and no choice of parameters.
- The domain tags keep a pack signature and an index signature apart. A signature from one cannot pass as the other.
- The manifest holds the SHA-256 of each file, so the one signature covers each byte that Weavon uses.
- Root keys that sign only the index can stay offline. A signing key that signs packs every day can change with no new release.
- The `sequence` field stops an attacker from sending an older index that still trusts a revoked key.
- An atomic rename never leaves a half-written pack under the final name. The check of the SHA-256 makes a second install of the same pack a no-op.
- `read_at` and `write` keep the memory of a plugin bounded by its own buffers. A 32-bit module cannot hold an input of many gigabytes.
- Fuel for each copied byte stops a plugin that reads the same input many times with few instructions.
- A separate process keeps the native code of an OCR engine out of the address space of Weavon. The workspace forbids `unsafe` code outside the audited boundary files, by 0004.

## Rejected options

- **A ZIP file with a signature entry.** A ZIP file has two directories that can disagree, the local headers and the central directory. A reader that trusts the wrong one reads bytes that the signature does not cover.
- **A signature over each file and no manifest.** A pack could lose a file or get an extra file with no failed check.
- **RSA signatures.** The keys and the signatures are much larger.
- **ECDSA signatures.** Each signature needs a secret number, and a weak number gives away the key.
- **Packs signed with the root key.** The root key would be online for each release of a pack, and a change of it would need a new release of Weavon.
- **No `sequence` in the index.** An older index would bring back a revoked key.
- **The input copied into linear memory, as the filter interface does.** A 32-bit module cannot address an input of many gigabytes, and each smaller input needs memory for the whole input.
- **memory64 modules.** The sandbox does not run them, and they still hold the whole input in memory.
- **OCR as a shared library.** 0004 rejects native plugins as shared libraries.
- **OCR built to WebAssembly.** The sandbox runs no SIMD and no threads, so the engine would be much slower than its native build.

## Not decided

- **The read limit of `read_at`.** The owner decides the default value of the largest `len`, and its field in `Context::limits`.
- **The pack folder.** The owner decides the path of the pack folder on each operating system.
