"""Builds the native extension from the Rust sources of the repository.

The build adds ``weavon._native`` when the package folder has no C library, so
``pip install ./bindings/python`` gives a complete package. The environment
variable ``WEAVON_PYTHON_NATIVE`` overrides this choice with ``1`` or ``0``.
A source distribution has no Rust sources, so it gives the ctypes backend.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

from setuptools import setup
from setuptools.command.build_py import build_py

PACKAGE = Path(__file__).resolve().parent
NATIVE = PACKAGE / "native"
ROOT = PACKAGE.parent.parent
EXTENSION = "_native.pyd" if sys.platform == "win32" else "_native.so"


def builds_extension() -> bool:
    choice = os.environ.get("WEAVON_PYTHON_NATIVE", "")
    if choice:
        return choice != "0"
    has_library = any((PACKAGE / "weavon").glob("*weavon_c.*"))
    return not has_library and NATIVE.is_dir() and shutil.which("cargo") is not None


def compile_extension() -> Path:
    cargo_home = Path(os.environ.get("CARGO_HOME") or Path.home() / ".cargo")
    remap = [f"--remap-path-prefix={cargo_home / 'registry' / 'src'}{os.sep}=", f"--remap-path-prefix={ROOT}=w"]
    command = [
        "cargo", "build", "--locked", "--profile", "dist", "--message-format", "json-render-diagnostics",
        "--config", f"target.'cfg(all())'.rustflags = {json.dumps(remap)}",
        # A shared library for musl uses the C library of the system.
        "--config", "target.'cfg(target_env = \"musl\")'.rustflags = ['-Ctarget-feature=-crt-static']",
    ]
    environment = {"MACOSX_DEPLOYMENT_TARGET": "12.0", **os.environ}
    build = subprocess.run(command, cwd=NATIVE, env=environment, stdout=subprocess.PIPE, text=True, check=True)
    for message in map(json.loads, build.stdout.splitlines()):
        if message["reason"] == "compiler-artifact" and message["target"]["name"] == "_native":
            return Path(message["filenames"][0])
    raise RuntimeError("cargo gave no library for weavon._native")


class BuildWithExtension(build_py):
    def run(self) -> None:
        super().run()
        if builds_extension():
            folder = PACKAGE if self.editable_mode else Path(self.build_lib)
            shutil.copy2(compile_extension(), folder / "weavon" / EXTENSION)


setup(cmdclass={"build_py": BuildWithExtension})
