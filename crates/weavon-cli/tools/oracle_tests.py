#!/usr/bin/env python3
"""Runs integration tests of weavon-cli with the Pandoc oracle in place of weavon.

Usage: oracle_tests.py TEST [TEST ...]    for example `oracle_tests.py pdf lua_scripts`

The tests `pdf` and `lua_scripts` start the program that `WEAVON_TEST_PROGRAM`
names. This tool sets it to a small wrapper that starts `$WEAVON_ORACLE_PANDOC`
(with `GHCRTS=-M3g`, under the name of the wrapper `pandoc`, so that a link named
`pandoc-lua` starts the interpreter) and drops a `--compat=pandoc-*` argument. A run with
`--compat=native` has no oracle result, so the wrapper exits with code 125.

Each test runs alone in its own process group, with standard input from
/dev/null and a limit of 120 seconds. At the limit the tool stops the whole
group, the oracle processes included. A test in WEAVON_ONLY checks a Weavon
limit or the native mode, so the tool does not run it. The tool exits with
code 1 when a test fails or times out.
"""

from __future__ import annotations

import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
LIMIT_SECONDS = 120
WEAVON_ONLY = {
    "lua_scripts": {
        "compile_resolves_partials_with_the_host_and_apply_bounds_rendering": "the template size limit of Weavon",
        "native_sandbox_hides_host_paths_env_vars_and_non_input_files_while_compat_matches_pandoc": "--compat=native runs first",
        "sandbox_write_loop_on_deep_div_stops_within_budget": "--compat=native and the Lua time limit of Weavon",
        "saved_pandoc_read_write_string_template_userdata_partials_extensions_and_dag_budget": "the template budget of Weavon",
        "the_interpreter_starts_interactive_prompt_on_a_terminal": "native mode: an empty line ends the prompt",
    },
}
WRAPPER = """#!{sh}
for arg do
  shift
  case "$arg" in
    --compat=native) echo "no oracle result for --compat=native" >&2; exit 125 ;;
    --compat=pandoc-*) ;;
    *) set -- "$@" "$arg" ;;
  esac
done
GHCRTS=-M3g exec {perl} -e 'exec {shift} @ARGV' {oracle} "${0##*/}" "$@"
"""


def quoted(text: str) -> str:
    return "'" + text.replace("'", "'\\''") + "'"


def test_binary(test: str) -> str:
    built = subprocess.run(
        ["cargo", "test", "-p", "weavon-cli", "--test", test, "--no-run", "--message-format=json"],
        cwd=ROOT, capture_output=True, text=True, check=True,
    )
    for line in built.stdout.splitlines():
        message = json.loads(line)
        if message.get("reason") == "compiler-artifact" and message["target"]["name"] == test and message.get("executable"):
            return message["executable"]
    sys.exit(f"oracle_tests: cargo built no test binary for {test}")


def run(binary: str, name: str, env: dict[str, str]) -> str:
    with subprocess.Popen([binary, "--exact", name], cwd=ROOT / "crates/weavon-cli", env=env,
                          stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                          text=True, start_new_session=True) as test:
        try:
            stdout, _ = test.communicate(timeout=LIMIT_SECONDS)
        except subprocess.TimeoutExpired:
            os.killpg(test.pid, signal.SIGKILL)
            test.communicate()
            return "TIMEOUT"
    return "PASS" if test.returncode == 0 and "1 passed" in stdout else "FAIL"


def main(tests: list[str]) -> int:
    oracle = os.environ.get("WEAVON_ORACLE_PANDOC")
    if not tests or not oracle:
        sys.exit("usage: WEAVON_ORACLE_PANDOC=PATH oracle_tests.py TEST [TEST ...]")
    sh, perl = shutil.which("sh"), shutil.which("perl")
    if not sh or not perl:
        sys.exit("oracle_tests: the PATH has no sh or no perl")
    failed = counted = 0
    with tempfile.TemporaryDirectory() as folder:
        wrapper = Path(folder, "pandoc")
        wrapper.write_text(
            WRAPPER.replace("{sh}", sh).replace("{perl}", quoted(perl)).replace("{oracle}", quoted(oracle)),
            encoding="utf-8",
        )
        wrapper.chmod(0o755)
        env = {**os.environ, "WEAVON_TEST_PROGRAM": str(wrapper)}
        for test in tests:
            binary = test_binary(test)
            listed = subprocess.run([binary, "--list", "--format", "terse"], capture_output=True, text=True, check=True)
            names = [line.removesuffix(": test") for line in listed.stdout.splitlines() if line.endswith(": test")]
            for name in names:
                reason = WEAVON_ONLY.get(test, {}).get(name)
                if reason is not None:
                    print(f"SKIP\t{test}::{name}\t({reason})")
                    continue
                result = run(binary, name, env)
                counted += 1
                failed += result != "PASS"
                print(f"{result}\t{test}::{name}", flush=True)
    print(f"{counted - failed} PASS, {failed} FAIL of {counted} counted tests")
    return 1 if failed or not counted else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
