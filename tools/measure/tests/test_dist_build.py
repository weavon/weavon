import json
import os
import re
import shlex
import shutil
import struct
import subprocess
import sys
import tempfile
import tomllib
import unittest
from dataclasses import dataclass
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[3]
sys.path[:0] = [str(ROOT / "tools/measure"), str(ROOT / "scripts")]
import dist_build
import workflow_yaml

LEDGER = ROOT / "tools/measure/size_ledger.py"
CALL = 'python -B tools/measure/dist_build.py build --target "$TARGET"'
OUTLINER = "-Cllvm-args=-enable-machine-outliner"
SIZE_FLAG = re.compile(r"-C(?:llvm-args|force-frame-pointers)=\S+")
BUILD_STEPS = {
    ".github/workflows/release.yml": "Build the stripped binary",
    ".github/workflows/benchmarks.yml": "Build stripped Weavon dist binary",
    ".github/workflows/speed-probe.yml": "Build the measured Weavon dist binary",
}


def to_bash_path(path: Path) -> str:
    text = path.as_posix()
    if os.name == "nt" and len(text) >= 2 and text[1] == ":":
        return f"/{text[0].lower()}{text[2:]}"
    return text


def stub(folder: Path, name: str, body: str) -> None:
    path = folder / name
    path.write_text("#!/bin/sh\n" + body, encoding="utf-8")
    path.chmod(0o755)


def elf(*alignments: int) -> bytes:
    headers = [struct.pack("<IIQQQQQQ", kind, 0, 0, 0, 0, 0, 0, align) for kind, align in [(4, 4), *((1, a) for a in alignments)]]
    head = struct.pack("<16sHHIQQQIHHHHHH", b"\x7fELF\x02\x01\x01", 2, 183, 1, 0, 64, 0, 0, 64, 56, len(headers), 0, 0, 0)
    return head + b"".join(headers)


def write_fake_cargo(folder: Path, with_bytes: int, without_bytes: int) -> None:
    script = folder / "fake_cargo.py"
    script.write_text(
        "import os, sys\n"
        "from pathlib import Path\n"
        "args = sys.argv[1:]\n"
        "target = args[args.index('--target') + 1]\n"
        "out = Path(os.environ['CARGO_TARGET_DIR']) / target / 'dist'\n"
        "out.mkdir(parents=True, exist_ok=True)\n"
        "assert 'CARGO_ENCODED_RUSTFLAGS' not in os.environ\n"
        f"n = {with_bytes} if {OUTLINER!r} in os.environ.get('RUSTFLAGS', '').split() else {without_bytes}\n"
        "(out / 'weavon').write_bytes(b'\\0' * n)\n",
        encoding="utf-8",
    )
    if os.name == "nt":
        (folder / "cargo.cmd").write_text(
            f'@"{sys.executable}" -B "{script}" %*\r\n',
            encoding="utf-8",
        )
    else:
        stub(folder, "cargo", f'exec "{sys.executable}" -B "{script}" "$@"\n')


def build_step(rel: str) -> tuple[str, list[str]]:
    """The `run:` script of the dist build step of `rel` and the targets of its matrix."""
    data = workflow_yaml.loads((ROOT / rel).read_text(encoding="utf-8"))
    for job in data["jobs"].values():
        for step in job.get("steps") or []:
            if step.get("name") == BUILD_STEPS[rel]:
                include = job["strategy"]["matrix"]["include"]
                return step["run"], [entry["target"] for entry in include]
    raise AssertionError(f"{rel} has no step {BUILD_STEPS[rel]!r}")


def measured_flags(target: str) -> list[str]:
    return SIZE_FLAG.findall(dist_build.build_env(ROOT, target, {})["RUSTFLAGS"])


class AppleLinker(unittest.TestCase):
    def test_fold_identical_functions_only_with_a_compatible_sdk(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            ld = Path(tmp) / "ld64.lld"
            ld.touch()
            sdk = Path(tmp) / "MacOSX26.5.sdk"
            sdk.mkdir()
            bad = subprocess.CompletedProcess([], 1)
            good = subprocess.CompletedProcess([], 0)
            with mock.patch.object(subprocess, "run", side_effect=[bad, good]) as run:
                flags = dist_build.apple_link_flags("aarch64-apple-darwin", ld, [sdk])
            self.assertEqual(flags, (
                f"-Clink-arg=-fuse-ld={ld}", "-Clink-arg=-Wl,--icf=all,-fixup_chains",
                "-Clink-arg=-isysroot", f"-Clink-arg={sdk}",
            ))
            self.assertNotIn("-isysroot", run.call_args_list[0].args[0])
            self.assertIn(str(sdk), run.call_args_list[1].args[0])
            with mock.patch.object(subprocess, "run", return_value=good):
                self.assertEqual(dist_build.apple_link_flags("aarch64-apple-darwin", ld, [sdk]), flags[:2])
            with mock.patch.object(subprocess, "run", return_value=bad):
                self.assertEqual(dist_build.apple_link_flags("aarch64-apple-darwin", ld, []), ())

    def test_the_linker_probe_uses_the_architecture_and_macos_version_of_the_target(self) -> None:
        good = subprocess.CompletedProcess([], 0)
        with tempfile.TemporaryDirectory() as tmp:
            ld = Path(tmp) / "ld64.lld"
            ld.touch()
            for target, arch, minimum in (
                ("aarch64-apple-darwin", "arm64", "12.0"),
                ("x86_64-apple-darwin", "x86_64", "13.0"),
            ):
                with self.subTest(target=target), mock.patch.object(subprocess, "run", return_value=good) as run:
                    dist_build.apple_link_flags(target, ld, [])
                    command = run.call_args.args[0]
                    self.assertEqual(command[command.index("-arch") + 1], arch)
                    self.assertIn(f"-mmacosx-version-min={minimum}", command)

    def test_apple_link_flags_apply_only_to_macos(self) -> None:
        with (
            mock.patch.object(sys, "platform", "darwin"),
            mock.patch.object(shutil, "which", return_value="/usr/bin/cc"),
            mock.patch.object(dist_build, "host_triple", return_value="aarch64-apple-darwin"),
            mock.patch.object(dist_build, "bundled_linkers", return_value=Path("/rust/bin")),
            mock.patch.object(dist_build, "apple_link_flags", return_value=("fold",)) as link,
            mock.patch.dict(os.environ, SDKROOT="/selected/sdk"),
        ):
            for target in ("aarch64-apple-darwin", "x86_64-apple-darwin"):
                with self.subTest(target=target):
                    self.assertIn("fold", dist_build.rustflags(target))
                    link.assert_called_once_with(target, Path("/rust/bin/ld64.lld"), [])
                    self.assertNotIn("fold", dist_build.rustflags(target, without="apple-icf"))
                    link.reset_mock()
            for other in ("aarch64-unknown-linux-gnu", "x86_64-pc-windows-msvc"):
                self.assertNotIn("fold", dist_build.rustflags(other))


@dataclass(frozen=True)
class Published:
    cargo: list[str]
    env: dict[str, str]
    codesign: str
    code: int
    stderr: str

    @property
    def size_flags(self) -> list[str]:
        return SIZE_FLAG.findall(self.env["RUSTFLAGS"])


def published(
    run: str, target: str, program: bytes | None = None, *, caller: dict[str, str] | None = None, lld: bool = True,
    host: str = "x86_64-unknown-linux-gnu",
) -> Published:
    bash = shutil.which("bash")
    if bash is None:
        raise AssertionError("bash must be available to run workflow build steps")
    with tempfile.TemporaryDirectory(prefix="weavon-dist-flags-") as tmp:
        folder = Path(tmp)
        bin_dir = folder / "bin"
        bin_dir.mkdir()
        gcc_ld = folder / "sysroot/lib/rustlib/x86_64-unknown-linux-gnu/bin/gcc-ld"
        gcc_ld.mkdir(parents=True)
        if lld:
            stub(gcc_ld, "ld.lld", "exit 0\n")
        sysroot_posix = to_bash_path(folder / "sysroot")
        call_posix = to_bash_path(folder / "call")
        codesign_posix = to_bash_path(folder / "codesign")
        python_posix = to_bash_path(Path(sys.executable))
        content = elf(65536, 65536) if target.startswith("aarch64-unknown-linux-") else b"#!/bin/sh\n"
        (folder / "program").write_bytes(content if program is None else program)
        stub(bin_dir, "rustc", f'[ "$1" = -vV ] && echo "host: {host}" || echo "{sysroot_posix}"\n')
        stub(bin_dir, "cargo", (
            f'{{ printf "%s\\0" "$@"; printf "\\0"; env -0; }} > "{call_posix}"\n'
            'mkdir -p "target/$TARGET/dist"\n'
            f'cp "{to_bash_path(folder / "program")}" "target/$TARGET/dist/weavon"\n'
            'chmod +x "target/$TARGET/dist/weavon"\n'
        ))
        for name in ("python", "python3"):
            stub(bin_dir, name, f'exec "{python_posix}" "$@"\n')
        stub(bin_dir, "codesign", f'printf "%s\\n" "$*" >> "{codesign_posix}"\n')
        for checkout in ("work", "work/weavon-src"):
            for tool in ("tools/paths.py", "tools/measure/dist_build.py", "tools/measure/sign_arm64.sh"):
                (folder / checkout / tool).parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(ROOT / tool, folder / checkout / tool)
        env = {
            "PATH": f"{to_bash_path(bin_dir)}:/usr/bin:/bin",
            "HOME": to_bash_path(folder),
            "TARGET": target,
            "EXE_EXT": "",
            "CANDIDATE": "base",
            "MSYS_NO_PATHCONV": "1",
            **(caller or {}),
        }
        if os.name == "nt":
            for key in ("SYSTEMROOT", "WINDIR", "TEMP", "TMP"):
                if key in os.environ:
                    env[key] = os.environ[key]
        done = subprocess.run([bash, "-eo", "pipefail", "-c", run], cwd=folder / "work", env=env, capture_output=True, text=True)
        call = folder / "call"
        argv, _, variables = (call.read_text(encoding="utf-8") if call.exists() else "").partition("\0\0")
        codesign = folder / "codesign"
        return Published(
            cargo=argv.split("\0"),
            env=dict(entry.split("=", 1) for entry in variables.split("\0") if "=" in entry),
            codesign=codesign.read_text(encoding="utf-8") if codesign.exists() else "",
            code=done.returncode,
            stderr=done.stderr,
        )


class PublishedBuild(unittest.TestCase):
    def published(self, run: str, target: str) -> Published:
        build = published(run, target)
        self.assertEqual(build.code, 0, build.stderr)
        return build

    def test_each_published_target_builds_with_the_measured_recipe(self) -> None:
        for rel in BUILD_STEPS:
            run, targets = build_step(rel)
            for target in targets:
                with self.subTest(workflow=rel, target=target):
                    build = self.published(run, target)
                    command = dist_build.cargo_command(target)
                    self.assertEqual(build.cargo, command[command.index("cargo") + 1:])
                    self.assertEqual(build.size_flags, measured_flags(target))
                    measured = dist_build.build_env(ROOT, target, {})
                    for name in sorted(set(measured) - {"RUSTFLAGS"}):
                        self.assertEqual(build.env.get(name), measured[name], name)

    def test_no_workflow_builds_the_program_without_the_recipe(self) -> None:
        own = re.compile(r"cargo (?:build|rustc)\b.*--profile dist\s.*-p weavon-cli\b")
        self.assertRegex('cargo build --locked --profile dist --target "$TARGET" -p weavon-cli --bin weavon', own)
        for path in sorted((ROOT / ".github/workflows").glob("*.yml")):
            with self.subTest(workflow=path.name):
                self.assertNotRegex(path.read_text(encoding="utf-8"), own)

    def test_only_the_apple_silicon_program_is_resigned_with_16_kib_pages(self) -> None:
        program = "target/aarch64-apple-darwin/dist/weavon"
        resign = f"--force --sign - --timestamp=none --pagesize 16384 {program}\n--verify --strict {program}\n"
        for rel in BUILD_STEPS:
            run, targets = build_step(rel)
            for target in targets:
                with self.subTest(workflow=rel, target=target):
                    expected = resign if target == "aarch64-apple-darwin" else ""
                    self.assertEqual(self.published(run, target).codesign, expected)

    def test_merge_functions_only_on_measured_targets(self) -> None:
        flag = "-Cllvm-args=-enable-global-merge-func"
        for target in ("aarch64-apple-darwin", "x86_64-unknown-linux-gnu"):
            with self.subTest(target=target):
                self.assertIn(flag, measured_flags(target))
                self.assertNotIn(flag, dist_build.rustflags(target, without="merge-functions"))
        for target in ("x86_64-apple-darwin", "aarch64-unknown-linux-gnu", "x86_64-unknown-linux-musl",
                       "x86_64-pc-windows-msvc"):
            with self.subTest(target=target):
                self.assertNotIn(flag, measured_flags(target))

    def test_block_layout_only_on_measured_targets(self) -> None:
        flag = "-Cllvm-args=-apply-ext-tsp-for-size"
        measured = {"aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-pc-windows-msvc"}
        _, targets = build_step(".github/workflows/release.yml")
        for target in targets:
            with self.subTest(target=target):
                self.assertEqual(flag in measured_flags(target), target in measured)
                self.assertNotIn(flag, dist_build.rustflags(target, without="block-layout"))

    def test_apple_silicon_keeps_two_inline_stores_per_copy(self) -> None:
        target = "aarch64-apple-darwin"
        flag = "-Cllvm-args=-max-store-memcpy=2"
        self.assertIn(flag, measured_flags(target))
        self.assertNotIn(flag, dist_build.rustflags(target, without="apple-silicon-copies"))
        self.assertNotIn(flag, measured_flags("aarch64-unknown-linux-gnu"))

    def test_only_apple_silicon_has_the_padding_and_loop_steps(self) -> None:
        steps = {
            "function-alignment": {"-Cllvm-args=-aarch64-code-layout-opt-enable=fcmp-fcsel"},
            "loop-setup": {
                "-Cllvm-args=-disable-machine-licm",
                "-Cllvm-args=-disable-lsr",
                "-Cllvm-args=-enable-load-pre=false",
                "-Cllvm-args=-split-spill-mode=size",
            },
        }
        _, targets = build_step(".github/workflows/release.yml")
        for target in targets:
            for step, flags in steps.items():
                with self.subTest(target=target, step=step):
                    expected = flags if target == "aarch64-apple-darwin" else set()
                    self.assertEqual(flags & set(measured_flags(target)), expected)
                    self.assertFalse(flags & set(dist_build.rustflags(target, without=step)))

    def test_only_the_program_crate_of_apple_silicon_gets_the_inline_hint_limit(self) -> None:
        flag = "-inlinehint-threshold=50"
        _, targets = build_step(".github/workflows/release.yml")
        for target in targets:
            with self.subTest(target=target):
                given = [arg for arg in dist_build.cargo_command(target) if flag in arg]
                crates = [arg.split(".rustflags=")[0] for arg in given]
                apple = target == "aarch64-apple-darwin"
                self.assertEqual(crates, ["--config=profile.dist.package.weavon-cli"] if apple else [])
                self.assertNotIn(flag, dist_build.build_env(ROOT, target, {})["RUSTFLAGS"])
                self.assertNotIn(flag, " ".join(dist_build.cargo_command(target, without="lto-inline-hints")))

    def test_only_apple_silicon_finds_system_functions_at_their_first_call(self) -> None:
        _, targets = build_step(".github/workflows/release.yml")
        for target in targets:
            with self.subTest(target=target):
                flags = shlex.split(dist_build.build_env(ROOT, target, {})["RUSTFLAGS"])
                linkers = [flag.removeprefix("-Clinker=") for flag in flags if flag.startswith("-Clinker=")]
                apple = target == "aarch64-apple-darwin"
                self.assertEqual("--cfg=weavon_lazy_imports" in flags, apple)
                self.assertEqual(len(linkers), int(apple))
                self.assertTrue(all(Path(linker).is_absolute() and os.access(linker, os.X_OK) for linker in linkers))
                self.assertFalse(set(dist_build.LAZY_IMPORTS) & set(dist_build.rustflags(target, without="lazy-imports")))

    @unittest.skipIf(os.name == "nt", "Windows does not start a shell script")
    def test_the_build_fails_when_the_selftest_of_the_program_fails(self) -> None:
        run, _ = build_step(".github/workflows/release.yml")
        target = "aarch64-apple-darwin"
        for status in (0, 1):
            with self.subTest(status=status):
                program = f'#!/bin/sh\n[ "$*" = selftest ] && exit {status}\nexit 2\n'.encode()
                self.assertEqual(published(run, target, program, host=target).code, status)

    def test_the_program_crate_has_no_symbols_unless_the_caller_keeps_them(self) -> None:
        for environ, stripped in (({}, True), ({"CARGO_PROFILE_DIST_STRIP": "false"}, False)):
            with self.subTest(environ=environ), mock.patch.dict(os.environ, environ):
                command = " ".join(dist_build.cargo_command("aarch64-apple-darwin"))
                self.assertEqual('weavon-cli.strip="symbols"' in command, stripped)

    def test_linux_x86_64_gnu_keeps_short_sequences_inline_with_frame_pointers(self) -> None:
        flags = ("-Cforce-frame-pointers=yes", "-Cllvm-args=-outliner-benefit-threshold=12")
        _, targets = build_step(".github/workflows/release.yml")
        for target in targets:
            measured = measured_flags(target)
            without = dist_build.rustflags(target, without="linux-frame-pointers")
            for flag in flags:
                with self.subTest(target=target, flag=flag):
                    self.assertEqual(flag in measured, target == "x86_64-unknown-linux-gnu")
                    self.assertNotIn(flag, without)

    def test_the_x86_64_linux_release_turns_on_the_machine_outliner(self) -> None:
        run, _ = build_step(".github/workflows/release.yml")
        for target in ("x86_64-unknown-linux-gnu", "x86_64-unknown-linux-musl"):
            with self.subTest(target=target):
                self.assertIn(OUTLINER, self.published(run, target).size_flags)
                self.assertIn(OUTLINER, measured_flags(target))

    def test_planted_fault_release_build_without_the_recipe(self) -> None:
        run, _ = build_step(".github/workflows/release.yml")
        self.assertIn(CALL, run)
        plain = run.replace(CALL, 'cargo build --locked --profile dist --target "$TARGET" -p weavon-cli --bin weavon')
        build = self.published(plain, "x86_64-unknown-linux-gnu")
        self.assertNotIn("RUSTFLAGS", build.env)
        self.assertNotIn("RUSTC_BOOTSTRAP", build.env)

    def test_the_flags_of_the_caller_do_not_replace_the_recipe(self) -> None:
        run, _ = build_step(".github/workflows/release.yml")
        caller = {"CARGO_ENCODED_RUSTFLAGS": "-Cdebuginfo=2", "RUSTFLAGS": "-Ctarget-cpu=native"}
        build = published(run, "aarch64-unknown-linux-musl", caller=caller)
        self.assertEqual(build.code, 0, build.stderr)
        self.assertNotIn("CARGO_ENCODED_RUSTFLAGS", build.env)
        flags = shlex.split(build.env["RUSTFLAGS"])
        for flag in ("-Ctarget-cpu=native", "-Ctarget-feature=+crt-static", "-Zlocation-detail=none"):
            self.assertIn(flag, flags)

    def test_a_linux_build_without_the_bundled_linker_stops_before_cargo(self) -> None:
        run, targets = build_step(".github/workflows/release.yml")
        for target in targets:
            with self.subTest(target=target):
                build = published(run, target, lld=False)
                if "-unknown-linux-" in target:
                    self.assertEqual(build.code, 1)
                    self.assertRegex(build.stderr, r"^error: .*ld\.lld")
                    self.assertEqual(build.cargo, [""])
                else:
                    self.assertEqual(build.code, 0, build.stderr)


class Arm64LinuxPages(unittest.TestCase):
    TARGETS = ("aarch64-unknown-linux-gnu", "aarch64-unknown-linux-musl")

    def test_a_program_with_smaller_pages_fails_the_build(self) -> None:
        run, _ = build_step(".github/workflows/release.yml")
        for target in self.TARGETS:
            for alignments, code in (((65536, 65536), 0), ((65536, 16384), 1), ((4096,), 1), ((), 1)):
                with self.subTest(target=target, alignments=alignments):
                    build = published(run, target, elf(*alignments))
                    self.assertEqual(build.code, code, build.stderr)
                    if code:
                        self.assertIn("not to 65536", build.stderr)

    def test_the_static_program_links_with_64_kib_pages(self) -> None:
        flags = shlex.split(dist_build.build_env(ROOT, "aarch64-unknown-linux-musl", {})["RUSTFLAGS"])
        self.assertEqual([flag for flag in flags if "max-page-size" in flag], ["-Clink-arg=-Wl,-z,max-page-size=65536"])


class StandardLibrary(unittest.TestCase):
    def test_the_recipe_names_only_crates_of_the_program(self) -> None:
        """Cargo ignores the settings of a crate that does not exist."""
        locked = {p["name"] for p in tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))["package"]}
        self.assertEqual(set(dist_build.HOT_CRATES) - locked, {"core", "alloc", "std"})

    def test_only_the_recipe_turns_on_unstable_compiler_options(self) -> None:
        self.assertEqual(dist_build.build_env(ROOT, "x86_64-unknown-linux-gnu", {})["RUSTC_BOOTSTRAP"], "1")
        for rel in ("Cargo.toml", ".cargo/config.toml", "Dockerfile", *(f".github/workflows/{p.name}" for p in (ROOT / ".github/workflows").glob("*.yml"))):
            with self.subTest(file=rel):
                self.assertNotRegex((ROOT / rel).read_text(encoding="utf-8"), r"RUSTC_BOOTSTRAP|cargo-features|\s-Z[a-z]")

    def test_symbols_keep_the_debug_file_of_the_windows_linker(self) -> None:
        target = "x86_64-pc-windows-msvc"
        for environ, stripped in (({}, True), ({"CARGO_PROFILE_DIST_DEBUG": "true"}, False)):
            with self.subTest(environ=environ):
                flags = shlex.split(dist_build.build_env(ROOT, target, environ)["RUSTFLAGS"])
                self.assertEqual("-Clink-arg=/DEBUG:NONE" in flags, stripped)
                self.assertIn("-Clink-arg=/OPT:ICF=5", flags)


class Probe(unittest.TestCase):
    """`size_ledger.py --probe STEP` builds without and with STEP and reports the saving."""

    def probe(self, with_bytes: int, without_bytes: int, *args: str, **caller: str) -> subprocess.CompletedProcess:
        with tempfile.TemporaryDirectory(prefix="weavon-probe-") as tmp:
            folder = Path(tmp)
            bin_dir = folder / "bin"
            bin_dir.mkdir()
            write_fake_cargo(bin_dir, with_bytes, without_bytes)
            env = {**os.environ, "PATH": f"{bin_dir}{os.pathsep}{os.environ['PATH']}", "CARGO_TARGET_DIR": str(folder / "target"), **caller}
            return subprocess.run([sys.executable, "-B", str(LEDGER), *args], env=env, capture_output=True, text=True)

    def test_the_probe_prints_the_bytes_that_the_step_saves(self) -> None:
        done = self.probe(900, 1000, "--probe", "x86-64-linux-outliner", "--target", "x86_64-unknown-linux-gnu", "--json",
                          CARGO_ENCODED_RUSTFLAGS="-Cdebuginfo=2")
        self.assertEqual(done.returncode, 0, done.stderr)
        report = json.loads(done.stdout)
        self.assertEqual((report["without_bytes"], report["with_bytes"], report["saved_bytes"]), (1000, 900, 100))

    def test_planted_fault_a_step_that_saves_nothing_fails(self) -> None:
        done = self.probe(1000, 1000, "--probe", "x86-64-linux-outliner", "--target", "x86_64-unknown-linux-gnu", "--json")
        self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
        self.assertEqual(json.loads(done.stdout)["saved_bytes"], 0)

    def test_a_step_of_another_target_is_refused(self) -> None:
        done = self.probe(900, 1000, "--probe", "aarch64-outliner", "--target", "x86_64-unknown-linux-gnu")
        self.assertEqual(done.returncode, 2)
        self.assertIn("does not apply to x86_64-unknown-linux-gnu", done.stderr)


if __name__ == "__main__":
    unittest.main()
