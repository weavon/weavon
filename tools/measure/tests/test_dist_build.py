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
SIZE_TARGETS = {"aarch64-apple-darwin", "x86_64-unknown-linux-gnu"}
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


def pe(at_start: tuple[str, ...], delayed: tuple[str, ...] = ()) -> bytes:
    """A PE32+ program with only the import table and the delay import table."""
    rva, raw = 0x2000, 0x400
    tables = 20 * (len(at_start) + 1) + 32 * (len(delayed) + 1)
    names, places = b"", {}
    for name in (*at_start, *delayed):
        places[name] = rva + tables + len(names)
        names += name.encode() + b"\0"
    body = b"".join(struct.pack("<5I", 1, 0, 0, places[name], 1) for name in at_start) + bytes(20)
    body += b"".join(struct.pack("<8I", 1, places[name], 1, 1, 1, 0, 0, 0) for name in delayed) + bytes(32) + names
    directories = [(0, 0)] * 16
    directories[1] = (rva, 20 * (len(at_start) + 1))
    if delayed:
        directories[13] = (rva + 20 * (len(at_start) + 1), 32 * (len(delayed) + 1))
    head = b"MZ".ljust(0x3C, b"\0") + struct.pack("<I", 0x40)
    head += b"PE\0\0" + struct.pack("<HHIIIHH", 0x8664, 1, 0, 0, 0, 240, 0x22)
    head += struct.pack("<H", 0x20B).ljust(108, b"\0") + struct.pack("<I", 16) + b"".join(struct.pack("<2I", *entry) for entry in directories)
    head += struct.pack("<8s6I2HI", b".rdata", len(body), rva, len(body), raw, 0, 0, 0, 0, 0x40000040)
    return head.ljust(raw, b"\0") + body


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


def package_settings(target: str, without: str | None = None) -> dict[str, dict[str, int | str | list[str]]]:
    """The level and the flags that the command gives to each package."""
    settings: dict[str, dict[str, int | str | list[str]]] = {}
    for arg in dist_build.cargo_command(target, without=without):
        if given := re.fullmatch(r"--config=profile\.dist\.package\.([\w-]+)\.([\w-]+)=(.*)", arg):
            settings.setdefault(given[1], {})[given[2]] = json.loads(given[3])
    return settings


class PublishedBuild(unittest.TestCase):
    def targets(self) -> list[str]:
        return build_step(".github/workflows/release.yml")[1]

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

    def test_the_library_flags_keep_the_static_runtime_and_leave_delay_loading_to_the_cli(self):
        flags = dist_build.library_rustflags("x86_64-pc-windows-msvc", {}).split()
        for flag in ("-Ctarget-feature=+crt-static", "-Clink-arg=/OPT:ICF=5", "-Clink-arg=/DEBUG:NONE"):
            self.assertIn(flag, flags)
        self.assertNotIn("-Clink-arg=/DELAYLOAD:ws2_32.dll", flags)
        self.assertNotIn("-Clink-arg=delayimp.lib", flags)
        arm = dist_build.library_rustflags("aarch64-apple-darwin", {}).split()
        self.assertIn("-Cllvm-args=-machine-outliner-reruns=1", arm)
        self.assertNotIn("-Zlocation-detail=none", arm)
        wasm = dist_build.library_rustflags("wasm32-unknown-unknown", {"CARGO_HOME": "cargo"})
        self.assertEqual(wasm, f"--remap-path-prefix=cargo/registry/src/= --remap-path-prefix={ROOT}=w")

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

    def test_the_padding_and_loop_steps_apply_only_to_measured_targets(self) -> None:
        padding = {"-Cllvm-args=-aarch64-code-layout-opt-enable=fcmp-fcsel"}
        loops = {
            "-Cllvm-args=-disable-machine-licm",
            "-Cllvm-args=-enable-load-pre=false",
            "-Cllvm-args=-split-spill-mode=size",
        }
        reduction = {"-Cllvm-args=-disable-lsr"}
        measured = {
            "aarch64-apple-darwin": {"function-alignment": padding, "loop-setup": loops | reduction},
            "x86_64-unknown-linux-gnu": {"loop-setup": loops},
        }
        _, targets = build_step(".github/workflows/release.yml")
        for target in targets:
            steps = measured.get(target, {})
            with self.subTest(target=target):
                expected = set().union(*steps.values())
                self.assertEqual((padding | loops | reduction) & set(measured_flags(target)), expected)
            for step, flags in steps.items():
                with self.subTest(target=target, step=step):
                    self.assertFalse(flags & set(dist_build.rustflags(target, without=step)))

    def test_generic_sharing_and_standard_library_levels_by_target(self) -> None:
        for target in self.targets():
            small = target in SIZE_TARGETS
            for without in (None, "share-generics", "small-std"):
                with self.subTest(target=target, without=without):
                    packages = package_settings(target, without)
                    for crate in dist_build.HOT_CRATES:
                        flags = packages[crate]["rustflags"]
                        self.assertEqual("-Zinline-mir=yes" in flags, not (small and crate == "alloc"))
                        own_copies = not small or (without == "share-generics" and crate != "alloc")
                        self.assertEqual("-Zshare-generics=no" in flags, own_copies)
                    for crate, default in (("core", 3), ("alloc", 3), ("std", "s")):
                        level = "z" if small and without != "small-std" else default
                        self.assertEqual(packages[crate]["opt-level"], level)

    def test_short_tails_merge_only_at_link_time_on_selected_targets(self) -> None:
        flag = "-tail-merge-size=1"
        _, targets = build_step(".github/workflows/release.yml")
        for target in targets:
            with self.subTest(target=target):
                command = dist_build.cargo_command(target)
                enabled = target in ("aarch64-apple-darwin", "x86_64-unknown-linux-gnu")
                self.assertEqual(flag in " ".join(command), enabled)
                self.assertNotIn(flag, " ".join(dist_build.rustflags(target)))
                self.assertNotIn(flag, " ".join(dist_build.cargo_command(target, without="short-tails")))

    def test_only_crates_with_marked_functions_turn_the_marks_on(self) -> None:
        mark = "#[cfg_attr(weavon_dist, optimize(speed))]"
        sources = (ROOT / "crates").glob("*/src/**/*.rs")
        marked = {path.relative_to(ROOT / "crates").parts[0] for path in sources if mark in path.read_text(encoding="utf-8")}
        self.assertEqual(marked, set(dist_build.MARK_FLAGS))
        for target in self.targets():
            for without in (None, "marked-functions"):
                with self.subTest(target=target, without=without):
                    packages = package_settings(target, without)
                    on = {crate for crate, given in packages.items() if "--cfg=weavon_dist" in given.get("rustflags", ())}
                    self.assertEqual(on, marked if target in SIZE_TARGETS and without is None else set())
                    self.assertTrue(all(packages[crate]["opt-level"] == "z" for crate in on))

    def test_the_lua_binding_is_inlined_on_the_size_targets(self) -> None:
        for target in self.targets():
            for without in (None, "inlined-mlua"):
                with self.subTest(target=target, without=without):
                    given = package_settings(target, without).get("mlua")
                    inlined = {"rustflags": list(dist_build.MIR_FLAGS)}
                    self.assertEqual(given, inlined if target in SIZE_TARGETS and without is None else None)

    def test_one_crate_exports_the_drop_code(self) -> None:
        for target in self.targets():
            for without in (None, "shared-generics-crate"):
                with self.subTest(target=target, without=without):
                    given = package_settings(target, without).get("weavon-ast-cold")
                    shared = {"opt-level": 0, "rustflags": list(dist_build.SHARED_FLAGS)}
                    self.assertEqual(given, shared if target in SIZE_TARGETS and without is None else None)

    def test_a_limit_on_copies_applies_to_crates_without_flags_of_their_own(self) -> None:
        for target in self.targets():
            for without in (None, "no-cross-crate-copies"):
                with self.subTest(target=target, without=without):
                    command = dist_build.cargo_command(target, without=without)
                    limit = [json.dumps([dist_build.NO_CROSS_CRATE_COPIES]), "[]"]
                    given = [arg.split(".rustflags=")[1] for arg in command if re.match(r'--config=profile\.dist\.(package\."\*"\.)?rustflags', arg)]
                    self.assertEqual(given, limit if target in SIZE_TARGETS and without is None else [])
                    self.assertEqual("".join(command).count(dist_build.NO_CROSS_CRATE_COPIES), len(given) // 2)

    def test_the_program_links_without_code_for_large_stack_frames(self) -> None:
        flag = dist_build.LTO_INLINE_STACK[0]
        for target in self.targets():
            with self.subTest(target=target):
                given = [arg.split(".rustflags=")[0] for arg in dist_build.cargo_command(target) if flag in arg]
                self.assertEqual(given, ["--config=profile.dist.package.weavon-cli"] if target in SIZE_TARGETS else [])

    def test_inline_cost_applies_only_to_the_final_link(self) -> None:
        _, targets = build_step(".github/workflows/release.yml")
        for target in targets:
            with self.subTest(target=target):
                command = " ".join(dist_build.cargo_command(target))
                flags = " ".join(dist_build.rustflags(target))
                without = " ".join(dist_build.cargo_command(target, without="lto-inline-cost"))
                for flag in ("-inline-threshold=0", "-inlinehint-threshold=20"):
                    self.assertEqual(flag in command, target == "x86_64-unknown-linux-gnu")
                    self.assertNotIn(flag, flags)
                    self.assertNotIn(flag, without)

    def test_only_the_program_crate_of_apple_silicon_gets_the_inline_hint_limit(self) -> None:
        flag = "-Cllvm-args=-inlinehint-threshold=50"
        for target in self.targets():
            for without in (None, "lto-inline-hints"):
                with self.subTest(target=target, without=without):
                    given = {crate for crate, settings in package_settings(target, without).items() if flag in settings.get("rustflags", ())}
                    apple = target == "aarch64-apple-darwin" and without is None
                    self.assertEqual(given, {"weavon-cli"} if apple else set())
                    self.assertNotIn(flag, dist_build.build_env(ROOT, target, {})["RUSTFLAGS"])

    def test_landing_pads_leave_each_crate_of_the_measured_targets(self) -> None:
        for target in self.targets():
            with self.subTest(target=target):
                flags = dist_build.rustflags(target)
                self.assertEqual(dist_build.NO_LANDING_PADS[0] in flags, target in SIZE_TARGETS)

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

    @unittest.skipIf(os.name == "nt", "Windows does not start a shell script, I-SETUP-04")
    def test_the_build_fails_when_the_selftest_of_the_program_fails(self) -> None:
        run, _ = build_step(".github/workflows/release.yml")
        target = "aarch64-apple-darwin"
        for status in (0, 1):
            with self.subTest(status=status):
                program = f'#!/bin/sh\n[ "$*" = selftest ] && exit {status}\nexit 2\n'.encode()
                self.assertEqual(published(run, target, program, host=target).code, status)

    def test_the_program_crate_has_no_symbols_unless_the_caller_keeps_them(self) -> None:
        for target in ("aarch64-apple-darwin", "x86_64-unknown-linux-gnu"):
            for environ, stripped in (({}, True), ({"CARGO_PROFILE_DIST_STRIP": "false"}, False)):
                with self.subTest(target=target, environ=environ), mock.patch.dict(os.environ, environ):
                    command = " ".join(dist_build.cargo_command(target))
                    self.assertEqual('weavon-cli.strip="symbols"' in command, stripped)

    def test_linux_x86_64_gnu_keeps_short_sequences_inline_with_frame_pointers(self) -> None:
        flags = ("-Cforce-frame-pointers=yes", "-Cllvm-args=-outliner-benefit-threshold=10")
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


class ManualStaging(unittest.TestCase):
    def test_pages_follow_the_executable_across_feature_changes(self):
        with tempfile.TemporaryDirectory() as tmp:
            dist = Path(tmp) / "build with spaces"
            for suffix, name in (("abc", "read"), ("def", "edit")):
                out = dist / "build" / f"weavon-cli-{suffix}" / "out"
                (out / "man").mkdir(parents=True)
                (out / "man/weavon.1").write_text("help")
                (out / f"man/weavon-{name}.1").write_text(name)
                (dist / "weavon.d").write_text(f"weavon: {out}/commands.rs other\n")
                dist_build.stage_man(dist)
                pages = {p.name: p.read_text() for p in (dist / "man").iterdir()}
                self.assertEqual(pages, {"weavon.1": "help", f"weavon-{name}.1": name})

    def test_pages_stage_into_host_dist_when_depfile_lives_under_target_triple(self):
        with tempfile.TemporaryDirectory() as tmp:
            target_dir = Path(tmp) / "target"
            dist = target_dir / "dist"
            dist.mkdir(parents=True)
            host = "x86_64-unknown-linux-gnu"
            origin = target_dir / host / "dist"
            with mock.patch.object(dist_build, "host_triple", return_value=host):
                for suffix, name in (("abc", "read"), ("def", "edit")):
                    out = origin / "build" / f"weavon-cli-{suffix}" / "out"
                    (out / "man").mkdir(parents=True)
                    (out / "man/weavon.1").write_text("help")
                    (out / f"man/weavon-{name}.1").write_text(name)
                    (origin / "weavon.d").write_text(f"weavon: {out}/commands.rs other\n")
                    dist_build.stage_man(dist)
                    pages = {p.name: p.read_text() for p in (dist / "man").iterdir()}
                    self.assertEqual(pages, {"weavon.1": "help", f"weavon-{name}.1": name})

    def test_target_triple_dist_reads_local_depfile_directly(self):
        with tempfile.TemporaryDirectory() as tmp:
            target_dir = Path(tmp) / "target"
            dist = target_dir / "aarch64-unknown-linux-gnu" / "dist"
            out = dist / "build" / "weavon-cli-abc" / "out"
            (out / "man").mkdir(parents=True)
            (out / "man/weavon.1").write_text("arm64-help")
            (dist / "weavon.d").write_text(f"weavon: {out}/commands.rs other\n")
            with mock.patch.object(dist_build, "host_triple", return_value="x86_64-unknown-linux-gnu"):
                dist_build.stage_man(dist)
            self.assertEqual((dist / "man/weavon.1").read_text(), "arm64-help")

    def test_missing_depfile_in_both_locations_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            dist = Path(tmp) / "target" / "dist"
            dist.mkdir(parents=True)
            for host in ("x86_64-unknown-linux-gnu", None):
                with self.subTest(host=host), mock.patch.object(dist_build, "host_triple", return_value=host):
                    with self.assertRaises(FileNotFoundError):
                        dist_build.stage_man(dist)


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


class WindowsImports(unittest.TestCase):
    TARGET = "x86_64-pc-windows-msvc"
    SYSTEM = ("KERNEL32.dll", "ntdll.dll", "bcryptprimitives.dll", "api-ms-win-core-synch-l1-2-0.dll")

    def test_a_static_runtime_and_a_delayed_winsock_have_no_fault(self) -> None:
        self.assertEqual(dist_build.import_faults(pe(self.SYSTEM, ("WS2_32.dll",))), [])

    def test_each_wrong_import_is_a_fault_with_the_name_of_the_dll(self) -> None:
        programs = {
            "VCRUNTIME140.dll": pe((*self.SYSTEM, "VCRUNTIME140.dll"), ("WS2_32.dll",)),
            "vcruntime140_1.dll": pe(self.SYSTEM, ("WS2_32.dll", "vcruntime140_1.dll")),
            "api-ms-win-crt-heap-l1-1-0.dll": pe((*self.SYSTEM, "api-ms-win-crt-heap-l1-1-0.dll"), ("WS2_32.dll",)),
            "WS2_32.dll": pe((*self.SYSTEM, "WS2_32.dll")),
            "ws2_32.dll": pe(self.SYSTEM),
        }
        for name, program in programs.items():
            with self.subTest(name):
                [fault] = dist_build.import_faults(program)
                self.assertIn(name, fault)

    def test_a_file_that_is_not_a_windows_program_is_a_fault(self) -> None:
        for program in (b"", elf(65536), pe(self.SYSTEM, ("WS2_32.dll",))[:0x410]):
            with self.subTest(size=len(program)):
                self.assertRegex("".join(dist_build.import_faults(program)), "no import tables")

    def test_only_the_windows_recipe_links_the_static_runtime_and_delays_winsock(self) -> None:
        wanted = {"-Clink-arg=/DELAYLOAD:ws2_32.dll", "-Clink-arg=delayimp.lib"}
        for target in build_step(".github/workflows/release.yml")[1]:
            with self.subTest(target=target):
                flags = set(shlex.split(dist_build.build_env(ROOT, target, {})["RUSTFLAGS"]))
                self.assertEqual("-Ctarget-feature=+crt-static" in flags, target == self.TARGET or target.endswith("-linux-musl"))
                self.assertEqual(wanted & flags, wanted if target == self.TARGET else set())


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
