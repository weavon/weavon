"""The public functions of the C ABI header and of the WebAssembly module, read from their declaration files."""

from __future__ import annotations

import re
from pathlib import Path

from source_anchor import Source

C_HEADER = "crates/weavon-c/include/weavon.h"
WASM_TYPES = "crates/weavon-wasm/js/weavon.d.ts"

C_FUNCTION_RE = re.compile(r"^[A-Za-z][\w ]*?[\s*](weavon_\w+)\(", re.MULTILINE)
WASM_METHOD_RE = re.compile(r"^  (\w+)\(", re.MULTILINE)


def c_abi_functions(root: Path) -> list[str]:
    source = Source(__file__, root / C_HEADER)
    return list(dict.fromkeys(match.group(1) for match in source.finditer(C_FUNCTION_RE.pattern, re.MULTILINE)))


def wasm_operations(root: Path) -> list[str]:
    source = Source(__file__, root / WASM_TYPES)
    body = source.search(r"^export declare class WeavonWasm \{\n(.*?)^\}", re.MULTILINE | re.DOTALL).group(1)
    return list(dict.fromkeys(WASM_METHOD_RE.findall(body)))
