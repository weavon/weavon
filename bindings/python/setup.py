from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import sysconfig
from pathlib import Path

from setuptools import Distribution, setup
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
    environment = {"MACOSX_DEPLOYMENT_TARGET": "13.0", **os.environ}
    # Cargo ignores the flags of --config when the environment has flags.
    encoded = environment.pop("CARGO_ENCODED_RUSTFLAGS", "")
    plain = environment.pop("RUSTFLAGS", "")
    flags = encoded.split("\x1f") if encoded else plain.split()
    cargo_home = Path(os.environ.get("CARGO_HOME") or Path.home() / ".cargo")
    flags += [f"--remap-path-prefix={cargo_home / 'registry' / 'src'}{os.sep}=", f"--remap-path-prefix={ROOT}=w"]
    command = [
        "cargo", "build", "--locked", "--profile", "dist", "--message-format", "json-render-diagnostics",
        "--config", f"target.'cfg(all())'.rustflags = {json.dumps(flags)}",
        # A shared library for musl uses the C library of the system.
        "--config", "target.'cfg(target_env = \"musl\")'.rustflags = ['-Ctarget-feature=-crt-static']",
    ]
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


class DistributionWithExtension(Distribution):
    def has_ext_modules(self) -> bool:
        return builds_extension()


# setuptools refuses the stable ABI on a free-threaded Python 3.14 (python/cpython issue 111506).
STABLE_ABI = builds_extension() and not sysconfig.get_config_var("Py_GIL_DISABLED")

setup(
    distclass=DistributionWithExtension,
    cmdclass={"build_py": BuildWithExtension},
    options={"bdist_wheel": {"py_limited_api": "cp39"}} if STABLE_ABI else {},
)
