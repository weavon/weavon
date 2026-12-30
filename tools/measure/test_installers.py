"""Tests of the release installers `install.sh` and `install.ps1`.

`install.sh` runs end to end against a local HTTP server that serves a fake
release. The fake `weavon` is a small shell script. The tests also check
that both installers, the release workflow and the `cargo binstall`
metadata use the same archive names.

Run: python3 -B -m unittest tools/measure/test_installers.py
"""

import functools
import hashlib
import http.server
import io
import os
import platform
import re
import shlex
import shutil
import subprocess
import sys
import tarfile
import tempfile
import threading
import unittest
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
INSTALL_SH = ROOT / "install.sh"
INSTALL_PS1 = ROOT / "install.ps1"
RELEASE = ROOT / ".github" / "workflows" / "release.yml"
CLI_MANIFEST = ROOT / "crates" / "weavon-cli" / "Cargo.toml"
TAG = "v0.1.0"
FAKE_WEAVON = b"#!/bin/sh\necho 'weavon 0.1.0'\n"
OTHER_PANDOC = b"#!/bin/sh\necho 'pandoc 3.13'\n"
UNIX_TARGET = "x86_64-unknown-linux-gnu"
SHELLS = [name for name in ("sh", "bash", "dash", "zsh") if shutil.which(name)]
FAKE_WGET = r"""#!/bin/sh
show=0 secure=0 out="" url=""
while [ "$#" -gt 0 ]; do
  case "$1:$WGET_KIND" in
    --help:gnu) printf '  -S,  --server-response           print server response\n       --https-only                only follow secure HTTPS links\n'; exit 0 ;;
    --help:wget2) printf '  -S  --server-response     Print the server response headers.\n      --https-only          Do not follow non-secure URLs.\n'; exit 0 ;;
    --help:busybox) printf 'Usage: wget [-cqS]\n\t-S    \t\tShow server response\n' >&2; exit 1 ;;
    --help:old-busybox) printf 'Usage: wget [-cq]\n' >&2; exit 1 ;;
    -q:* | --spider:*) ;;
    -S:gnu | -S:busybox) show=1 ;;
    -S:wget2 | --https-only:gnu) ;;
    --https-only:wget2) secure=1 ;;
    -O:*) out="$2"; shift ;;
    -*) echo "wget: unrecognized option: $1" >&2; exit 1 ;;
    *) url="$1" ;;
  esac
  shift
done
[ "$show" -eq 0 ] || printf '  HTTP/1.1 302 Found\r\n  %s\r\n  HTTP/1.1 200 OK\r\n' "$WGET_LOCATION" >&2
case "$url" in */releases/latest) exit 0 ;; esac
name="${url##*/}"
[ -f "$WGET_ROOT/$name" ] || { echo "wget: server returned error: HTTP/1.1 404 Not Found" >&2; exit 1; }
case "$secure$WGET_LOCATION" in 1*" http:"*) name=/dev/null ;; *) name="$WGET_ROOT/$name" ;; esac
cat "$name" > "$out"
"""
# With `--retry`, curl 8.14.1 of macOS exits 0 after a failure that it does not retry, such as HTTP 404.
FAKE_CURL_WITH_RETRY_FAULT = """#!/bin/sh
"$REAL_CURL" "$@"
status=$?
case " $* " in *" --retry "*) exit 0 ;; esac
exit "$status"
"""
INSTALLER_TOOLS_WITHOUT_DOWNLOADERS = ("sh", "awk", "basename", "cat", "chmod", "cp", "cut", "dirname", "find", "grep", "gzip", "head", "ln", "mkdir", "mktemp",
                   "mv", "openssl", "readlink", "rm", "sed", "sha256sum", "shasum", "tail", "tar", "tr", "uname", "wc")


def host_target():
    """Returns the target that install.sh detects, or None on other systems."""
    system = {"Darwin": "apple-darwin", "Linux": "unknown-linux-gnu"}.get(platform.system())
    arch = {"arm64": "aarch64", "aarch64": "aarch64", "x86_64": "x86_64",
            "amd64": "x86_64"}.get(platform.machine().lower())
    if system is None or arch is None:
        return None
    if system == "apple-darwin" and arch == "x86_64":
        translated = subprocess.run(["sysctl", "-n", "sysctl.proc_translated"],
                                    capture_output=True, text=True, check=False)
        if translated.stdout.strip() == "1":
            arch = "aarch64"
    return f"{arch}-{system}"


def write_release(root, target, tamper=False, binary=FAKE_WEAVON):
    """Writes the archive and the checksum file of a fake release."""
    folder = Path(root) / TAG
    folder.mkdir(parents=True, exist_ok=True)
    name = f"weavon-{TAG}-{target}"
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w:gz") as tar:
        directory = tarfile.TarInfo(name)
        directory.type = tarfile.DIRTYPE
        directory.mode = 0o755
        tar.addfile(directory)
        member = tarfile.TarInfo(f"{name}/weavon")
        member.size = len(binary)
        member.mode = 0o755
        tar.addfile(member, io.BytesIO(binary))
    data = buffer.getvalue()
    (folder / f"{name}.tar.gz").write_bytes(data)
    digest = hashlib.sha256(data + (b"x" if tamper else b"")).hexdigest()
    (folder / f"{name}.tar.gz.sha256").write_text(f"{digest}  {name}.tar.gz\n")


def write_windows_release(root, binary):
    """Writes the zip and the checksum file of a fake Windows release."""
    folder = Path(root) / TAG
    folder.mkdir(parents=True, exist_ok=True)
    name = f"weavon-{TAG}-x86_64-pc-windows-msvc"
    member = zipfile.ZipInfo(f"{name}/weavon.exe")
    member.create_system = 3
    member.external_attr = 0o100755 << 16
    archive = folder / f"{name}.zip"
    with zipfile.ZipFile(archive, "w") as zf:
        zf.writestr(member, binary)
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    (folder / f"{name}.zip.sha256").write_text(f"{digest}  {name}.zip\n")


def pwsh_env(home):
    """Returns an environment that turns off PowerShell telemetry and keeps its caches in home."""
    env = dict(os.environ, NO_COLOR="1", POWERSHELL_TELEMETRY_OPTOUT="1",
               TMPDIR=str(home), TMP=str(home), TEMP=str(home),
               POWERSHELL_UPDATECHECK="Off")
    if os.name != "nt":
        for name in ("HOME", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME"):
            env[name] = str(Path(home) / name)
    return env


class QuietHandler(http.server.SimpleHTTPRequestHandler):
    def do_GET(self):
        if self.server.first_statuses:
            self.send_error(self.server.first_statuses.pop(0))
        else:
            super().do_GET()

    def log_request(self, code="-", size="-"):
        self.server.paths.append(self.path)

    def log_message(self, *args):
        pass


class Release:
    """A fake release on a local HTTP server."""

    def __init__(self, root):
        handler = functools.partial(QuietHandler, directory=str(root))
        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
        self.server.paths = []
        self.server.first_statuses = []
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.url = f"http://127.0.0.1:{self.server.server_address[1]}"

    def close(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join()


@unittest.skipUnless(shutil.which("sh") and shutil.which("curl") and shutil.which("tar"),
                     "install.sh needs sh, curl and tar")
class InstallShTest(unittest.TestCase):
    def setUp(self):
        self.temp = Path(tempfile.mkdtemp(prefix="weavon-installer-"))
        self.home = self.temp / "home"
        self.home.mkdir()
        self.bin = self.temp / "bin"
        self.release = self.temp / "release"
        self.server = Release(self.release)

    def tearDown(self):
        self.server.close()
        shutil.rmtree(self.temp, ignore_errors=True)

    def run_installer(self, *args, target=UNIX_TARGET, extra=None, piped=None, set_version_and_dir=True, cwd=None,
                      shell="sh"):
        """Runs install.sh, or pipes the text `piped` into the shell as `curl | sh` does."""
        env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "TMPDIR": str(self.temp),
            "HOME": str(self.home),
            "SHELL": "/bin/zsh",
            "NO_COLOR": "1",
            "WEAVON_RELEASE_BASE_URL": self.server.url,
        }
        if target is not None:
            env["WEAVON_TARGET"] = target
        env.update(extra or {})
        env = {name: value for name, value in env.items() if value is not None}
        script = [str(INSTALL_SH)] if piped is None else ["-s", "--"]
        options = ["--version", TAG, "--dir", str(self.bin)] if set_version_and_dir else []
        return subprocess.run([shell, *script, *options, *args],
                              env=env, capture_output=True, text=True, check=False, timeout=60,
                              input=piped, cwd=cwd)

    def keeps_modes(self):
        probe = self.temp / "mode-probe"
        probe.write_bytes(b"")
        probe.chmod(0o640)
        return probe.stat().st_mode & 0o777 == 0o640

    def assert_weavon_runs(self, path):
        self.assertTrue(os.access(path, os.X_OK), path)
        if self.keeps_modes():
            self.assertEqual(path.stat().st_mode & 0o777, 0o755)
        result = subprocess.run([str(path), "--version"], capture_output=True, text=True,
                                check=True)
        self.assertEqual(result.stdout, "weavon 0.1.0\n")

    def leftovers(self):
        return sorted(p.name for p in self.bin.glob(".weavon.install.*")) if self.bin.exists() else []

    def test_syntax_is_posix_sh(self):
        result = subprocess.run(["sh", "-n", str(INSTALL_SH)], capture_output=True, text=True,
                                check=False)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(os.access(INSTALL_SH, os.X_OK), "install.sh is executable")
        if shutil.which("shellcheck"):
            check = subprocess.run(["shellcheck", "-s", "sh", str(INSTALL_SH)],
                                   capture_output=True, text=True, check=False)
            self.assertEqual(check.returncode, 0, check.stdout)

    def test_a_cut_off_download_runs_nothing(self):
        write_release(self.release, UNIX_TARGET)
        lines = INSTALL_SH.read_text(encoding="utf-8").splitlines(keepends=True)
        for cut in [*range(20, len(lines), 9), len(lines) - 1]:
            with self.subTest(lines=cut):
                self.run_installer(piped="".join(lines[:cut]))
                self.assertEqual(self.server.server.paths, [])
                self.assertFalse(self.bin.exists())
                self.assertEqual(list(self.home.iterdir()), [])
        result = self.run_installer(piped="".join(lines))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assert_weavon_runs(self.bin / "weavon")

    def test_each_shell_installs_and_uninstalls(self):
        write_release(self.release, UNIX_TARGET)
        zshrc = self.home / ".zshrc"
        for shell in SHELLS:
            for piped in (None, INSTALL_SH.read_text(encoding="utf-8")):
                with self.subTest(shell=shell, piped=piped is not None):
                    installed = self.run_installer("--as-pandoc", shell=shell, piped=piped)
                    self.assertEqual(installed.returncode, 0, installed.stderr)
                    self.assert_weavon_runs(self.bin / "pandoc")
                    self.assertEqual(zshrc.read_text(), f'# Added by weavon installer\nexport PATH="{self.bin}:$PATH"\n')
                    removed = self.run_installer("--uninstall", shell=shell, piped=piped)
                    self.assertEqual(removed.returncode, 0, removed.stderr)
                    self.assertEqual(list(self.bin.iterdir()), [])
                    self.assertEqual(zshrc.read_text(), "")

    def test_each_shell_installs_on_a_linux_system_with_an_unknown_ldd(self):
        for libc in ("gnu", "musl"):
            write_release(self.release, f"x86_64-unknown-linux-{libc}")
        tools = self.temp / "tools"
        tools.mkdir()
        (tools / "uname").write_text('#!/bin/sh\ncase "$1" in -s) echo Linux ;; -m) echo x86_64 ;; *) exit 1 ;; esac\n')
        (tools / "ldd").write_text("#!/bin/sh\necho unknown\n")
        for tool in tools.iterdir():
            tool.chmod(0o755)
        for shell in SHELLS:
            with self.subTest(shell=shell):
                result = self.run_installer(target=None, shell=shell,
                                            extra={"PATH": f"{tools}:{os.environ.get('PATH', '/usr/bin:/bin')}"})
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assert_weavon_runs(self.bin / "weavon")

    def test_fresh_install_detects_the_target_and_verifies_the_binary(self):
        target = host_target()
        if target is None:
            self.skipTest("install.sh has no target for this system")
        write_release(self.release, target)
        result = self.run_installer(target=None)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assert_weavon_runs(self.bin / "weavon")
        archive = f"/{TAG}/weavon-{TAG}-{target}.tar.gz"
        self.assertEqual(self.server.server.paths, [archive, f"{archive}.sha256"])
        self.assertIn("checked the SHA-256 checksum", result.stdout)
        self.assertIn(f"installed weavon 0.1.0 to {self.bin}/weavon", result.stdout)
        zshrc = self.home / ".zshrc"
        self.assertTrue(zshrc.is_file(), "install.sh should add install dir to ~/.zshrc")
        self.assertIn(f'export PATH="{self.bin}:$PATH"', zshrc.read_text())
        self.assertIn(f"added {self.bin} to PATH in {zshrc}", result.stdout)
        self.assertIn("weavon doctor", result.stdout)
        self.assertNotIn("\033[", result.stdout)
        self.assertEqual(self.leftovers(), [])
        self.assertFalse((self.bin / "pandoc").exists())

    def test_no_modify_path_and_idempotent_profile_updates(self):
        write_release(self.release, UNIX_TARGET)
        no_mod = self.run_installer("--no-modify-path")
        self.assertEqual(no_mod.returncode, 0, no_mod.stderr)
        zshrc = self.home / ".zshrc"
        self.assertFalse(zshrc.exists(), "--no-modify-path must not touch ~/.zshrc")
        self.assertIn(f"{self.bin} is not on your PATH", no_mod.stdout)
        self.assertIn(f"printf '%s\\n' 'export PATH=\"{self.bin}:$PATH\"' >> ~/.zshrc", no_mod.stdout)

        env_no_mod = self.run_installer(extra={"WEAVON_NO_MODIFY_PATH": "1"})
        self.assertEqual(env_no_mod.returncode, 0, env_no_mod.stderr)
        self.assertFalse(zshrc.exists(), "WEAVON_NO_MODIFY_PATH=1 must not touch ~/.zshrc")

        first = self.run_installer()
        self.assertEqual(first.returncode, 0, first.stderr)
        content_first = zshrc.read_text()
        self.assertEqual(content_first.count(str(self.bin)), 1)

        second = self.run_installer()
        self.assertEqual(second.returncode, 0, second.stderr)
        self.assertEqual(zshrc.read_text(), content_first, "profile update must be idempotent")
        self.assertIn("already adds", second.stdout)

        fish_run = self.run_installer(extra={"SHELL": "/usr/bin/fish"})
        self.assertEqual(fish_run.returncode, 0, fish_run.stderr)
        fish_cfg = self.home / ".config" / "fish" / "config.fish"
        self.assertTrue(fish_cfg.is_file())
        self.assertIn(f"fish_add_path '{self.bin}'", fish_cfg.read_text())

    def test_a_version_without_v_and_a_second_install_work(self):
        write_release(self.release, UNIX_TARGET)
        first = self.run_installer()
        self.assertEqual(first.returncode, 0, first.stderr)
        env = {"PATH": f"{self.bin}:{os.environ.get('PATH', '')}"}
        second = self.run_installer(extra=env)
        self.assertEqual(second.returncode, 0, second.stderr)
        self.assertNotIn("not on your PATH", second.stdout)
        self.assert_weavon_runs(self.bin / "weavon")

    def test_a_tampered_checksum_installs_nothing(self):
        write_release(self.release, UNIX_TARGET, tamper=True)
        result = self.run_installer()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("SHA-256 checksum", result.stderr)
        self.assertIn("does not match", result.stderr)
        self.assertFalse((self.bin / "weavon").exists())
        self.assertEqual(self.leftovers(), [])
        self.bin.mkdir(parents=True, exist_ok=True)
        (self.bin / "weavon").write_bytes(b"old program")
        again = self.run_installer()
        self.assertNotEqual(again.returncode, 0)
        self.assertEqual((self.bin / "weavon").read_bytes(), b"old program")

    def curl_with_retry_fault(self):
        folder = self.temp / "fake-curl"
        folder.mkdir(exist_ok=True)
        (folder / "curl").write_text(FAKE_CURL_WITH_RETRY_FAULT)
        (folder / "curl").chmod(0o755)
        return {"PATH": f"{folder}:{os.environ.get('PATH', '/usr/bin:/bin')}", "REAL_CURL": shutil.which("curl")}

    def test_a_missing_release_file_reports_a_failed_download(self):
        archive = f"{TAG}/weavon-{TAG}-{UNIX_TARGET}.tar.gz"
        for base in (self.server.url, self.release.as_uri()):
            for curl in ({}, self.curl_with_retry_fault()):
                for missing in (archive, f"{archive}.sha256"):
                    with self.subTest(base=base, missing=missing, fake_curl=bool(curl)):
                        write_release(self.release, UNIX_TARGET)
                        (self.release / missing).unlink()
                        self.server.server.paths.clear()
                        result = self.run_installer(extra={"WEAVON_RELEASE_BASE_URL": base, **curl})
                        self.assertEqual(result.returncode, 1, result.stdout)
                        self.assertIn(f"could not download {base}/{missing}.", result.stderr)
                        for later_step in ("SHA-256", "awk:", "sha256sum:", "shasum:"):
                            self.assertNotIn(later_step, result.stderr)
                        self.assertLessEqual(self.server.server.paths.count(f"/{missing}"), 1)
                        self.assertFalse(self.bin.exists())

    def test_an_empty_release_file_reports_a_failed_download(self):
        archive = f"{TAG}/weavon-{TAG}-{UNIX_TARGET}.tar.gz"
        for empty in (archive, f"{archive}.sha256"):
            with self.subTest(empty=empty):
                write_release(self.release, UNIX_TARGET)
                (self.release / empty).write_bytes(b"")
                result = self.run_installer()
                self.assertEqual(result.returncode, 1, result.stdout)
                self.assertIn(f"could not download {self.server.url}/{empty}.", result.stderr)
                self.assertFalse(self.bin.exists())

    def test_a_server_that_is_busy_gets_a_second_request(self):
        write_release(self.release, UNIX_TARGET)
        self.server.server.first_statuses.append(503)
        result = self.run_installer(extra=self.curl_with_retry_fault())
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assert_weavon_runs(self.bin / "weavon")
        archive = f"/{TAG}/weavon-{TAG}-{UNIX_TARGET}.tar.gz"
        self.assertEqual(self.server.server.paths, [archive, archive, f"{archive}.sha256"])

    def test_upgrade_keeps_the_working_pandoc_link(self):
        write_release(self.release, UNIX_TARGET)
        self.bin.mkdir()
        (self.bin / "weavon").write_bytes(OTHER_PANDOC)
        link = self.bin / "pandoc"
        link.symlink_to("./weavon")
        result = self.run_installer("--as-pandoc")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(os.readlink(link), "./weavon")
        self.assertEqual(link.read_bytes(), FAKE_WEAVON)

    def test_install_dir_with_a_colon_stays_out_of_path(self):
        write_release(self.release, UNIX_TARGET)
        self.bin = self.temp / "tools:文"
        result = self.run_installer()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assert_weavon_runs(self.bin / "weavon")
        self.assertFalse((self.home / ".zshrc").exists())
        self.assertIn("PATH", result.stdout)
        self.assertIn(str(self.bin / "weavon"), result.stdout)

    def test_download_under_a_literal_backslash_and_spaces(self):
        binary = (b'#!/bin/sh\ncase "$0" in "$TMPDIR"/* | */bin/weavon) ;; *) exit 1 ;; esac\n'
                  + f"echo weavon {TAG[1:]}\n".encode())
        write_release(self.release, UNIX_TARGET, binary=binary)
        work = self.temp / "文 [1]\\ tmp"
        work.mkdir()
        digest = self.temp / "sha256sum"
        digest.write_text(
            "#!/bin/sh\n"
            f"exec {shlex.quote(sys.executable)} -c "
            + shlex.quote(
                "import hashlib, pathlib, sys\n"
                "if len(sys.argv) > 1:\n"
                "    p = sys.argv[1]\n"
                "    h = hashlib.sha256(pathlib.Path(p).read_bytes()).hexdigest()\n"
                "    print(('\\\\' if '\\\\' in p else '') + h + '  ' + p)\n"
                "else:\n"
                "    print(hashlib.sha256(sys.stdin.buffer.read()).hexdigest() + '  -')\n"
            )
            + ' "$@"\n'
        )
        digest.chmod(0o755)
        result = self.run_installer(extra={"TMPDIR": str(work), "PATH": f"{self.temp}:{os.environ['PATH']}"})
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(list(work.iterdir()), [])
        self.assert_weavon_runs(self.bin / "weavon")

    def test_install_works_when_tmpdir_does_not_exist(self):
        write_release(self.release, UNIX_TARGET)
        missing_tmp = self.temp / "no-such-tmpdir"
        result = self.run_installer(extra={"TMPDIR": str(missing_tmp)})
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assert_weavon_runs(self.bin / "weavon")
        self.assertFalse(missing_tmp.exists())

    def test_as_pandoc_links_refuses_a_foreign_pandoc_and_uninstall_cleans_up(self):
        write_release(self.release, UNIX_TARGET)
        result = self.run_installer("--as-pandoc")
        self.assertEqual(result.returncode, 0, result.stderr)
        link = self.bin / "pandoc"
        self.assertTrue(link.is_symlink())
        self.assertEqual(os.readlink(link), "weavon")
        self.assert_weavon_runs(link)
        again = self.run_installer(extra={"WEAVON_AS_PANDOC": "1"})
        self.assertEqual(again.returncode, 0, again.stderr)
        self.assertEqual(os.readlink(link), "weavon")

        removed = self.run_installer("--uninstall")
        self.assertEqual(removed.returncode, 0, removed.stderr)
        self.assertFalse((self.bin / "weavon").exists())
        self.assertFalse(link.exists() or link.is_symlink())

        link.write_bytes(OTHER_PANDOC)
        link.chmod(0o755)
        refused = self.run_installer("--as-pandoc")
        self.assertNotEqual(refused.returncode, 0)
        self.assertIn("is not a link to weavon", refused.stderr)
        self.assertIn("--force", refused.stderr)
        self.assertEqual(link.read_bytes(), OTHER_PANDOC)
        self.assertFalse((self.bin / "weavon").exists(), "a refused link changes nothing")
        self.assertEqual(self.server.server.paths, [
            f"/{TAG}/weavon-{TAG}-{UNIX_TARGET}.tar.gz",
            f"/{TAG}/weavon-{TAG}-{UNIX_TARGET}.tar.gz.sha256",
        ] * 2)

        plain = self.run_installer()
        self.assertEqual(plain.returncode, 0, plain.stderr)
        kept = self.run_installer("--uninstall")
        self.assertEqual(kept.returncode, 0, kept.stderr)
        self.assertIn("kept", kept.stdout)
        self.assertFalse((self.bin / "weavon").exists())
        self.assertEqual(link.read_bytes(), OTHER_PANDOC)

        forced = self.run_installer("--as-pandoc", "--force")
        self.assertEqual(forced.returncode, 0, forced.stderr)
        self.assertTrue(link.is_symlink())
        self.assertEqual(os.readlink(link), "weavon")
        saved = self.bin / "pandoc.weavon-saved"
        self.assertIn(f"saved the old {link} as {saved}", forced.stdout)
        self.assertEqual(saved.read_bytes(), OTHER_PANDOC)

        restored = self.run_installer("--uninstall")
        self.assertEqual(restored.returncode, 0, restored.stderr)
        self.assertIn(f"restored {link} from {saved}", restored.stdout)
        self.assertFalse(link.is_symlink())
        self.assertEqual(link.read_bytes(), OTHER_PANDOC)
        self.assertTrue(os.access(link, os.X_OK))
        self.assertFalse(saved.exists())

        fake_bin = self.temp / "fake-bin"
        fake_bin.mkdir()
        (fake_bin / "ln").write_text("#!/bin/sh\nexit 1\n")
        (fake_bin / "ln").chmod(0o755)
        broken = self.run_installer("--as-pandoc", "--force", extra={
            "PATH": f"{fake_bin}:{os.environ.get('PATH', '/usr/bin:/bin')}"})
        self.assertNotEqual(broken.returncode, 0)
        self.assertIn(f"put the old {link} back", broken.stdout)
        self.assertIn(f"could not link {link} to weavon.", broken.stderr)
        self.assertFalse((self.bin / "weavon").exists())
        self.assertFalse(link.is_symlink())
        self.assertEqual(link.read_bytes(), OTHER_PANDOC)
        self.assertFalse(saved.exists())
        self.run_installer("--uninstall")

        saved.write_bytes(b"older program")
        taken = self.run_installer("--as-pandoc", "--force")
        self.assertNotEqual(taken.returncode, 0)
        self.assertIn(f"{saved} already exists", taken.stderr)
        self.assertEqual(link.read_bytes(), OTHER_PANDOC)
        self.assertEqual(saved.read_bytes(), b"older program")
        self.assertFalse((self.bin / "weavon").exists(), "a refused link changes nothing")

    def test_uninstall_restores_a_saved_link_whose_target_is_gone(self):
        write_release(self.release, UNIX_TARGET)
        target = self.temp / "opt" / "pandoc"
        target.parent.mkdir()
        target.write_bytes(OTHER_PANDOC)
        self.bin.mkdir()
        link = self.bin / "pandoc"
        link.symlink_to(target)
        forced = self.run_installer("--as-pandoc", "--force")
        self.assertEqual(forced.returncode, 0, forced.stderr)
        saved = self.bin / "pandoc.weavon-saved"
        self.assertEqual(os.readlink(saved), str(target))

        target.unlink()
        restored = self.run_installer("--uninstall")
        self.assertEqual(restored.returncode, 0, restored.stderr)
        self.assertIn(f"restored {link} from {saved}", restored.stdout)
        self.assertEqual(os.readlink(link), str(target))
        self.assertFalse(os.path.lexists(saved))

    def run_with_wget(self, location, *args, base="https://example.org/download", kind="gnu", set_version_and_dir=True):
        tools = self.temp / "tools"
        tools.mkdir(exist_ok=True)
        for name in INSTALLER_TOOLS_WITHOUT_DOWNLOADERS:
            found = shutil.which(name)
            if found and not (tools / name).exists():
                (tools / name).symlink_to(found)
        (tools / "wget").write_text(FAKE_WGET)
        (tools / "wget").chmod(0o755)
        write_release(self.release, UNIX_TARGET)
        return self.run_installer(*args, set_version_and_dir=set_version_and_dir, extra={
            "PATH": str(tools), "WEAVON_RELEASE_BASE_URL": base, "WGET_ROOT": str(self.release / TAG),
            "WGET_LOCATION": location, "WGET_KIND": kind})

    def test_wget_refuses_a_redirect_from_https(self):
        for kind, location in (("gnu", "Location: http://example.org/a"), ("gnu", "Location:ftp://example.org/a"),
                               ("busybox", "location: HTTP://example.org/a"), ("wget2", "Location: http://example.org/a")):
            with self.subTest(kind=kind, location=location):
                result = self.run_with_wget(location, kind=kind)
                self.assertNotEqual(result.returncode, 0, result.stdout)
                self.assertIn("redirects to a URL that is not HTTPS", result.stderr)
                self.assertFalse((self.bin / "weavon").exists())

    def test_wget_follows_each_redirect_that_stays_on_https(self):
        for kind, location in (("gnu", "Location: https://objects.example.org/a?b=http://c"), ("busybox", "location: /a"),
                               ("gnu", "Location: relative/weavon.tar.gz"), ("gnu", "Location: ../a?b=http://c"),
                               ("busybox", "location: //objects.example.org/a"), ("gnu", "Location: ?b=1"),
                               ("wget2", "Location: https://objects.example.org/a")):
            with self.subTest(kind=kind, location=location):
                result = self.run_with_wget(location, kind=kind)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assert_weavon_runs(self.bin / "weavon")

    def test_wget_takes_a_redirect_of_a_local_http_mirror(self):
        result = self.run_with_wget("Location: http://127.0.0.1/a", base="http://127.0.0.1/download")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assert_weavon_runs(self.bin / "weavon")

    def test_an_old_busybox_wget_without_headers_still_installs(self):
        result = self.run_with_wget("", kind="old-busybox")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assert_weavon_runs(self.bin / "weavon")

    def test_wget_reports_why_a_download_failed(self):
        result = self.run_with_wget("Server: example", "--version", f"{TAG}-missing", kind="busybox")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("404 Not Found", result.stderr)

    def test_the_latest_release_comes_only_from_an_https_redirect(self):
        for scheme, code in (("https", 0), ("http", 1)):
            with self.subTest(scheme=scheme):
                result = self.run_with_wget(f"Location: {scheme}://example.org/releases/tag/{TAG}",
                                            "--dir", str(self.bin), set_version_and_dir=False)
                self.assertEqual(result.returncode, code, result.stdout + result.stderr)
                if code:
                    self.assertIn("could not find the latest release", result.stderr)

    def test_the_latest_release_of_a_relative_redirect(self):
        result = self.run_with_wget(f"Location: tag/{TAG}", "--dir", str(self.bin), set_version_and_dir=False)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f"installing weavon {TAG}", result.stdout)

    def test_an_option_with_an_empty_value_stops_before_a_download(self):
        for args in (["--version="], ["--version", ""], ["--dir="], ["--dir", ""]):
            with self.subTest(args=args):
                result = self.run_installer(*args)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(f"option {args[0].rstrip('=')} needs a value", result.stderr)
                self.assertEqual(self.server.server.paths, [])

    def test_a_home_folder_without_HOME_stops_before_a_download(self):
        write_release(self.release, UNIX_TARGET)
        for folder in ("~", "~/", "~/bin", None):
            with self.subTest(folder=folder):
                result = self.run_installer("--version", TAG, set_version_and_dir=False,
                                            extra={"HOME": None, "WEAVON_INSTALL_DIR": folder})
                self.assertEqual(result.returncode, 1, result.stdout)
                self.assertIn("no install folder. Set HOME or use --dir DIR.", result.stderr)
                self.assertEqual(self.server.server.paths, [])
        for folder in ("~", "~/bin", None):
            with self.subTest(folder=folder, home=True):
                result = self.run_installer("--version", TAG, set_version_and_dir=False, extra={"WEAVON_INSTALL_DIR": folder})
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assert_weavon_runs(self.home / (folder or "~/.local/bin").lstrip("~/") / "weavon")

    def test_a_folder_name_is_literal_text_in_each_profile(self):
        write_release(self.release, UNIX_TARGET)
        marker = self.temp / "marker"
        self.bin = self.temp / f"a $(touch {marker.name}) `touch {marker.name}` $HOME \"q\" it's \\ \\\\ & end"
        for name, profile in (("zsh", ".zshrc"), ("bash", None), ("sh", ".profile")):
            shell = shutil.which(name)
            if shell is None:
                continue
            with self.subTest(shell=name):
                extra = {"SHELL": shell}
                if profile is None:
                    profile = ".bash_profile" if platform.system() == "Darwin" else ".bashrc"
                path = self.home / profile
                first_entry = ["-c", '. "$1" && printf %s "${PATH%:/usr/bin:/bin}"', name, str(path)]

                def entry():
                    probe = subprocess.run([shell, *first_entry], env={"HOME": str(self.home), "PATH": "/usr/bin:/bin"},
                                           cwd=self.temp, capture_output=True, text=True, check=True, timeout=30)
                    self.assertFalse(marker.exists(), path.read_text())
                    return probe.stdout

                shown = self.run_installer("--no-modify-path", extra=extra)
                self.assertEqual(shown.returncode, 0, shown.stderr)
                command = next(line for line in shown.stdout.splitlines() if line.startswith("  printf "))
                subprocess.run([shell, "-c", command], env={"HOME": str(self.home), "PATH": "/usr/bin:/bin"},
                               cwd=self.temp, check=True, timeout=30)
                self.assertEqual(entry(), str(self.bin))
                path.unlink()

                path.write_text("export KEEP=1\n")
                self.assertEqual(self.run_installer(extra=extra).returncode, 0)
                self.assertEqual(entry(), str(self.bin))
                written = path.read_text()
                self.assertIn("already adds", self.run_installer(extra=extra).stdout)
                self.assertEqual(path.read_text(), written)
                self.assertEqual(self.run_installer("--uninstall", extra=extra).returncode, 0)
                self.assertEqual(path.read_text(), "export KEEP=1\n")

    def test_a_folder_name_is_literal_text_in_the_fish_profile(self):
        write_release(self.release, UNIX_TARGET)
        self.bin = self.temp / "it's $(x) \\ end"
        extra = {"SHELL": "/usr/bin/fish"}
        self.assertEqual(self.run_installer(extra=extra).returncode, 0)
        config = self.home / ".config" / "fish" / "config.fish"
        escaped = str(self.bin).replace("\\", "\\\\").replace("'", "\\'")
        self.assertEqual(config.read_text(), f"# Added by weavon installer\nfish_add_path '{escaped}'\n")
        fish = shutil.which("fish")
        if fish:
            probe = subprocess.run([fish, "--no-config", "-c", f"source {shlex.quote(str(config))}; string join \\n $PATH"],
                                   env={"HOME": str(self.home), "PATH": "/usr/bin:/bin"},
                                   capture_output=True, text=True, check=True, timeout=30)
            self.assertIn(str(self.bin), probe.stdout.splitlines())
        self.assertEqual(self.run_installer("--uninstall", extra=extra).returncode, 0)
        self.assertEqual(config.read_text(), "")

    def test_only_the_whole_path_line_counts_as_present(self):
        write_release(self.release, UNIX_TARGET)
        line = f'export PATH="{self.bin}:$PATH"'
        for other in (f"# note about {self.bin}-extra", f"# {line}", f'export PATH="{self.bin}-extra:$PATH"'):
            with self.subTest(other=other):
                zshrc = self.home / ".zshrc"
                zshrc.write_text(f"{other}\n")
                result = self.run_installer()
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(zshrc.read_text(), f"{other}\n# Added by weavon installer\n{line}\n")

    def test_a_folder_with_a_line_break_is_refused(self):
        for folder in (f"{self.bin}\nx", f"{self.bin}\rx", f"{self.bin}\r", f"{self.bin}\r\n"):
            for given in ({"args": ("--dir", folder)}, {"extra": {"WEAVON_INSTALL_DIR": folder}}):
                with self.subTest(folder=folder, given=given):
                    result = self.run_installer("--version", TAG, *given.get("args", ()),
                                                extra=given.get("extra"), set_version_and_dir=False)
                    self.assertEqual(result.returncode, 1, result.stdout)
                    self.assertIn("must not hold a line break", result.stderr)
                    self.assertEqual(self.server.server.paths, [])
                    self.assertEqual(list(self.home.iterdir()), [])

    def test_a_relative_folder_works_from_each_later_folder(self):
        write_release(self.release, UNIX_TARGET)
        start = self.temp.resolve() / "start"
        start.mkdir()
        for folder, absolute in (("./mybin", start / "mybin"), ("mybin", start / "mybin"), ("a/b", start / "a" / "b"),
                                 (".", start), ("./", start), ("-x", start / "-x"), ("..", start.parent), ("../up", start.parent / "up"),
                                 ("a/./b//../c/", start / "a" / "c")):
            with self.subTest(folder=folder):
                zshrc = self.home / ".zshrc"
                installed = self.run_installer("--version", TAG, "--dir", folder, set_version_and_dir=False, cwd=start)
                self.assertEqual(installed.returncode, 0, installed.stderr)
                self.assertEqual(zshrc.read_text(), f'# Added by weavon installer\nexport PATH="{absolute}:$PATH"\n')
                found = subprocess.run(["sh", "-c", '. "$HOME/.zshrc" && weavon --version'], cwd=self.temp,
                                       env={"HOME": str(self.home), "PATH": "/usr/bin:/bin"},
                                       capture_output=True, text=True, check=False, timeout=30)
                self.assertTrue(found.stdout.startswith("weavon "), found.stderr)
                again = self.run_installer("--version", TAG, "--dir", f"{absolute}/", set_version_and_dir=False)
                self.assertIn("already adds", again.stdout, again.stderr)
                removed = self.run_installer("--uninstall", "--dir", str(absolute), set_version_and_dir=False)
                self.assertEqual(removed.returncode, 0, removed.stderr)
                self.assertFalse(Path(absolute, "weavon").exists())
                self.assertEqual(zshrc.read_text(), "")
                zshrc.unlink()

    def test_a_relative_folder_next_to_the_current_folder_stays_when_the_current_folder_goes(self):
        write_release(self.release, UNIX_TARGET)
        parent = self.temp.resolve()
        start = parent / "start"
        start.mkdir()
        installed = self.run_installer("--version", TAG, "--dir", "../up", set_version_and_dir=False, cwd=start)
        self.assertEqual(installed.returncode, 0, installed.stderr)
        start.rmdir()
        found = subprocess.run(["sh", "-c", '. "$HOME/.zshrc" && command -v weavon'],
                               env={"HOME": str(self.home), "PATH": "/usr/bin:/bin"},
                               capture_output=True, text=True, check=False, timeout=30)
        self.assertEqual(found.stdout, f"{parent}/up/weavon\n")

    def test_a_relative_folder_in_the_root_folder_has_one_slash(self):
        relative = self.temp.resolve().relative_to("/")
        for folder, absolute in ((f"./{relative}", f"/{relative}"), (f"../{relative}", f"/{relative}"), (f"//{relative}//", f"/{relative}")):
            with self.subTest(folder=folder):
                result = self.run_installer("--uninstall", "--dir", folder, set_version_and_dir=False, cwd="/")
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout, f"weavon: nothing to remove in {absolute}\n")

    def test_uninstall_removes_the_path_line_of_an_older_installer(self):
        zshrc = self.home / ".zshrc"
        for folder in (f"{self.bin}/", "./mybin"):
            with self.subTest(folder=folder):
                zshrc.write_text(f'# Added by weavon installer\nexport PATH="{folder}:$PATH"\n')
                result = self.run_installer("--uninstall", "--dir", folder, set_version_and_dir=False, cwd=self.temp)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(zshrc.read_text(), "")

    def test_a_relative_folder_needs_a_current_folder(self):
        write_release(self.release, UNIX_TARGET)
        gone = self.temp / "gone"
        for name in SHELLS:
            with self.subTest(shell=name):
                gone.mkdir()
                result = subprocess.run(
                    [name, "-c", 'cd "$1" && rmdir "$1" && exec env -u PWD "$2" "$3" --uninstall --dir ./x', name, gone, name, INSTALL_SH],
                    env={"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "HOME": str(self.home)},
                    capture_output=True, text=True, check=False, timeout=30)
                self.assertEqual(result.returncode, 1, result.stdout)
                self.assertIn("the current folder does not exist", result.stderr)

    def test_help_and_bad_options(self):
        result = subprocess.run(["sh", str(INSTALL_SH), "--help"], capture_output=True,
                                text=True, check=False)
        self.assertEqual(result.returncode, 0)
        for word in ("--version TAG", "--dir DIR", "--as-pandoc", "--force", "--no-modify-path",
                     "--uninstall", "WEAVON_RELEASE_BASE_URL"):
            self.assertIn(word, result.stdout)
        bad = self.run_installer("--colour")
        self.assertNotEqual(bad.returncode, 0)
        self.assertIn("unknown option '--colour'", bad.stderr)
        missing = subprocess.run(["sh", str(INSTALL_SH), "--dir"], capture_output=True,
                                 text=True, check=False)
        self.assertNotEqual(missing.returncode, 0)
        self.assertIn("needs a value", missing.stderr)

    def test_refuses_a_directory_at_the_binary_destination(self):
        write_release(self.release, UNIX_TARGET)
        dest = self.bin / "weavon"
        dest.mkdir(parents=True)
        result = self.run_installer()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("is a folder", result.stderr)
        self.assertNotIn("installed ", result.stdout)
        self.assertTrue(dest.is_dir())
        self.assertEqual(list(dest.iterdir()), [])
        self.assertEqual(self.leftovers(), [])

    def test_musl_target_installs_via_override(self):
        musl_target = "x86_64-unknown-linux-musl"
        write_release(self.release, musl_target)
        result = self.run_installer(target=musl_target)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assert_weavon_runs(self.bin / "weavon")
        archive = f"/{TAG}/weavon-{TAG}-{musl_target}.tar.gz"
        self.assertEqual(self.server.server.paths, [archive, f"{archive}.sha256"])

    def test_android_termux_detects_aarch64_musl(self):
        musl_target = "aarch64-unknown-linux-musl"
        write_release(self.release, musl_target)
        fake_bin = self.temp / "fake-bin"
        fake_bin.mkdir()
        fake_uname = fake_bin / "uname"
        fake_uname.write_text(
            "#!/bin/sh\n"
            "case \"$1\" in\n"
            "  -s) echo Linux ;;\n"
            "  -m) echo aarch64 ;;\n"
            "  -o) echo Android ;;\n"
            "  *) echo Linux ;;\n"
            "esac\n"
        )
        fake_uname.chmod(0o755)
        env = {"PATH": f"{fake_bin}:{os.environ.get('PATH', '/usr/bin:/bin')}"}
        result = self.run_installer(target=None, extra=env)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assert_weavon_runs(self.bin / "weavon")
        archive = f"/{TAG}/weavon-{TAG}-{musl_target}.tar.gz"
        self.assertEqual(self.server.server.paths, [archive, f"{archive}.sha256"])

    def test_fails_when_installed_binary_fails_version_check(self):
        failing = b"#!/bin/sh\ncase \"$0\" in */bin/weavon) exit 1 ;; esac\necho 'weavon 0.1.0'\n"
        write_release(self.release, UNIX_TARGET, binary=failing)
        result = self.run_installer()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("failed to run", result.stderr)
        self.assertNotIn("installed weavon", result.stdout)
        self.assertEqual(self.leftovers(), [])
        self.assertFalse((self.bin / "weavon").exists())

        previous = self.bin / "weavon"
        previous.write_bytes(FAKE_WEAVON)
        previous.chmod(0o755)
        result = self.run_installer()
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(previous.read_bytes(), FAKE_WEAVON)
        self.assert_weavon_runs(previous)
        self.assertEqual(self.leftovers(), [])

    def test_bash_profile_selection_preserves_existing_login_files(self):
        write_release(self.release, UNIX_TARGET)
        bash = shutil.which("bash")
        self.assertIsNotNone(bash, "bash is required for login shell verification")

        # 1. Existing ~/.profile only: must edit ~/.profile and never create ~/.bash_profile.
        for case_name, existing_file in (
            ("profile_only", ".profile"),
            ("bash_login_only", ".bash_login"),
            ("bash_profile_only", ".bash_profile"),
            ("none", None),
        ):
            with self.subTest(case=case_name):
                home = self.temp / f"bash-home-{case_name}"
                home.mkdir()
                bin_dir = self.temp / f"bash-bin-{case_name}"
                if existing_file is not None:
                    (home / existing_file).write_text(f"export MYVAR=from_{case_name}\n")
                env = {
                    "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
                    "HOME": str(home),
                    "SHELL": "/bin/bash",
                    "NO_COLOR": "1",
                    "WEAVON_RELEASE_BASE_URL": self.server.url,
                    "WEAVON_TARGET": UNIX_TARGET,
                }
                result = subprocess.run(
                    ["sh", str(INSTALL_SH), "--version", TAG, "--dir", str(bin_dir)],
                    env=env, capture_output=True, text=True, check=False, timeout=60,
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                if platform.system() == "Darwin":
                    expected = existing_file or ".bash_profile"
                else:
                    expected = existing_file or ".bashrc"
                self.assertTrue((home / expected).is_file(), f"expected {expected} to be edited")
                self.assertIn(f'export PATH="{bin_dir}:$PATH"', (home / expected).read_text())
                if existing_file == ".profile":
                    self.assertFalse((home / ".bash_profile").exists(), "must not shadow ~/.profile")
                    self.assertFalse((home / ".bash_login").exists(), "must not shadow ~/.profile")
                if existing_file == ".bash_login":
                    self.assertFalse((home / ".bash_profile").exists(), "must not shadow ~/.bash_login")
                if platform.system() == "Darwin" or existing_file is not None:
                    login_env = {"HOME": str(home), "PATH": "/usr/bin:/bin"}
                    probe = subprocess.run(
                        [bash, "-l", "-c", 'printf "%s|%s\\n" "${MYVAR:-}" "$(command -v weavon || true)"'],
                        env=login_env, capture_output=True, text=True, check=True, timeout=30,
                    )
                    expected_var = f"from_{case_name}" if existing_file else ""
                    self.assertEqual(probe.stdout.strip(), f"{expected_var}|{bin_dir}/weavon")

        # 2. POSIX sh edits ~/.profile and fish respects XDG_CONFIG_HOME.
        sh_home = self.temp / "sh-home"
        sh_home.mkdir()
        sh_bin = self.temp / "sh-bin"
        sh_res = subprocess.run(
            ["sh", str(INSTALL_SH), "--version", TAG, "--dir", str(sh_bin)],
            env={
                "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
                "HOME": str(sh_home),
                "SHELL": "/bin/sh",
                "NO_COLOR": "1",
                "WEAVON_RELEASE_BASE_URL": self.server.url,
                "WEAVON_TARGET": UNIX_TARGET,
            },
            capture_output=True, text=True, check=False, timeout=60,
        )
        self.assertEqual(sh_res.returncode, 0, sh_res.stderr)
        self.assertIn(f'export PATH="{sh_bin}:$PATH"', (sh_home / ".profile").read_text())

        xdg_dir = self.temp / "xdg-config"
        fish_res = self.run_installer(extra={"SHELL": "/usr/bin/fish", "XDG_CONFIG_HOME": str(xdg_dir)})
        self.assertEqual(fish_res.returncode, 0, fish_res.stderr)
        self.assertIn(f"fish_add_path '{self.bin}'", (xdg_dir / "fish" / "config.fish").read_text())

    def test_zsh_respects_zdotdir(self):
        write_release(self.release, UNIX_TARGET)
        zdotdir = self.temp / "custom-zdotdir"
        zdotdir.mkdir()
        result = self.run_installer(extra={"SHELL": "/bin/zsh", "ZDOTDIR": str(zdotdir)})
        self.assertEqual(result.returncode, 0, result.stderr)
        zdot_zshrc = zdotdir / ".zshrc"
        self.assertTrue(zdot_zshrc.is_file(), "install.sh must write to $ZDOTDIR/.zshrc")
        self.assertFalse((self.home / ".zshrc").exists(), "install.sh must not write to $HOME/.zshrc when ZDOTDIR is set")
        self.assertIn(f'export PATH="{self.bin}:$PATH"', zdot_zshrc.read_text())
        zsh = shutil.which("zsh")
        if zsh:
            probe = subprocess.run(
                [zsh, "-i", "-c", "command -v weavon"],
                env={"HOME": str(self.home), "ZDOTDIR": str(zdotdir), "PATH": "/usr/bin:/bin"},
                capture_output=True, text=True, check=True, timeout=30,
            )
            self.assertEqual(probe.stdout.strip(), str(self.bin / "weavon"))

    def test_uninstall_removes_path_block_and_is_idempotent(self):
        write_release(self.release, UNIX_TARGET)
        zshrc = self.home / ".zshrc"
        original = (
            "export MYVAR=keep_me\n"
            "# Added by weavon installer\n"
            'export PATH="/other/weavon/bin:$PATH"\n'
            "# user comment\n"
        )
        zshrc.write_text(original)
        install_res = self.run_installer()
        self.assertEqual(install_res.returncode, 0, install_res.stderr)
        self.assertIn(f'export PATH="{self.bin}:$PATH"', zshrc.read_text())

        first_uninstall = self.run_installer("--uninstall")
        self.assertEqual(first_uninstall.returncode, 0, first_uninstall.stderr)
        self.assertIn(f"removed {self.bin} from PATH in {zshrc}", first_uninstall.stdout)
        self.assertEqual(zshrc.read_text(), original, "uninstall must restore profile byte-for-byte")

        second_uninstall = self.run_installer("--uninstall")
        self.assertEqual(second_uninstall.returncode, 0, second_uninstall.stderr)
        self.assertIn("nothing to remove", second_uninstall.stdout)
        self.assertEqual(zshrc.read_text(), original, "second uninstall must make zero changes")

        # Also check ZDOTDIR uninstall cleans $ZDOTDIR/.zshrc.
        zdotdir = self.temp / "zdot-uninstall"
        zdotdir.mkdir()
        zdot_zshrc = zdotdir / ".zshrc"
        zdot_original = "export ZDOT_VAR=1\n"
        zdot_zshrc.write_text(zdot_original)
        self.assertEqual(
            self.run_installer(extra={"SHELL": "/bin/zsh", "ZDOTDIR": str(zdotdir)}).returncode, 0
        )
        self.assertEqual(
            self.run_installer("--uninstall", extra={"SHELL": "/bin/zsh", "ZDOTDIR": str(zdotdir)}).returncode,
            0,
        )
        self.assertEqual(zdot_zshrc.read_text(), zdot_original)

    def test_readonly_profile_reports_readonly_and_prints_working_command(self):
        write_release(self.release, UNIX_TARGET)
        zshrc = self.home / ".zshrc"
        zshrc.write_text("# read-only profile\n")
        zshrc.chmod(0o444)
        try:
            result = self.run_installer()
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn(str(zshrc), result.stdout)
            self.assertIn("read-only", result.stdout)
            export_cmd = f'export PATH="{self.bin}:$PATH"'
            self.assertIn(export_cmd, result.stdout)
            self.assertNotIn(">> ~/.zshrc", result.stdout)
            self.assertEqual(zshrc.read_text(), "# read-only profile\n")
            probe = subprocess.run(
                ["sh", "-c", f'{export_cmd}; command -v weavon'],
                env={"HOME": str(self.home), "PATH": "/usr/bin:/bin"},
                capture_output=True, text=True, check=True, timeout=30,
            )
            self.assertEqual(probe.stdout.strip(), str(self.bin / "weavon"))
        finally:
            zshrc.chmod(0o644)


def reported_install_path(stdout):
    """Returns the installed path from an installer's `installed weavon ... to <path>` line."""
    match = re.search(r"^weavon: installed weavon .+ to (.+)$", stdout, re.MULTILINE)
    if match is None:
        raise AssertionError(f"missing 'installed weavon ... to <path>' line in stdout:\n{stdout}")
    return Path(match.group(1).rstrip("\r\n"))


def assert_reported_install_path(case, stdout, installed, expected_dir_name):
    """Asserts that stdout reports the same installed file and keeps the target folder name."""
    reported = reported_install_path(stdout)
    case.assertTrue(os.path.samefile(reported, installed), f"{reported} does not refer to {installed}")
    case.assertEqual(reported.parent.name, expected_dir_name)
    case.assertEqual(reported.name, installed.name)


@unittest.skipUnless(os.name == "nt" and shutil.which("pwsh") and os.environ.get("WEAVON_BIN"),
                     "the install.ps1 install test needs Windows, pwsh and WEAVON_BIN")
class InstallPs1Test(unittest.TestCase):
    """install.ps1 installs a release zip from a local server, and -Uninstall removes it."""

    def test_install_and_uninstall(self):
        temp = Path(tempfile.mkdtemp(prefix="weavon-ps1-")).resolve()
        self.addCleanup(shutil.rmtree, temp, ignore_errors=True)
        write_windows_release(temp / "release", Path(os.environ["WEAVON_BIN"]).read_bytes())
        release = Release(temp / "release")
        self.addCleanup(release.close)
        bin_dir = temp / "bin"
        pwsh = ["pwsh", "-NoProfile", "-File", str(INSTALL_PS1)]
        subprocess.run([*pwsh, "-Version", TAG, "-InstallDir", str(bin_dir), "-ReleaseBaseUrl", release.url,
                        "-NoModifyPath"], env=pwsh_env(temp), check=True)
        version = subprocess.run([str(bin_dir / "weavon.exe"), "--version"], capture_output=True, text=True,
                                 encoding="utf-8", check=True)
        self.assertTrue(version.stdout.startswith("weavon "), version.stdout)
        subprocess.run([*pwsh, "-InstallDir", str(bin_dir), "-Uninstall"], env=pwsh_env(temp), check=True)
        self.assertFalse((bin_dir / "weavon.exe").exists(), "-Uninstall must remove weavon.exe")


@unittest.skipUnless(shutil.which("pwsh") and (os.name != "nt" or os.environ.get("WEAVON_BIN")),
                     "I-SETUP-01. The Pandoc installer test needs pwsh and, on Windows, WEAVON_BIN.")
class InstallPs1PandocTest(unittest.TestCase):
    """install.ps1 -AsPandoc saves another pandoc.exe, and -Uninstall puts it back."""

    def setUp(self):
        self.temp = Path(tempfile.mkdtemp(prefix="weavon-ps1-")).resolve()
        self.addCleanup(shutil.rmtree, self.temp, ignore_errors=True)
        binary = (Path(os.environ["WEAVON_BIN"]).read_bytes() if os.name == "nt"
                  else FAKE_WEAVON)
        write_windows_release(self.temp / "release", binary)
        self.server = Release(self.temp / "release")
        self.addCleanup(self.server.close)
        self.bin = self.temp / "bin"
        self.pandoc = self.bin / "pandoc.exe"
        self.saved = self.bin / "pandoc.exe.weavon-saved"
        self.weavon = self.bin / "weavon.exe"

    def run_installer(self, *args, shims="", path_option="-NoModifyPath"):
        env = dict(pwsh_env(self.temp), PROCESSOR_ARCHITECTURE="AMD64")
        env.pop("PROCESSOR_ARCHITEW6432", None)
        env.pop("WEAVON_AS_PANDOC", None)
        env.update(TEST_INSTALLER=str(INSTALL_PS1), TEST_INSTALL_DIR=str(self.bin), TEST_WORK=str(self.temp))
        command = ("[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); "
                   "$OutputEncoding = [Text.UTF8Encoding]::new($false); "
                   f"try {{ & {{ {shims} & $env:TEST_INSTALLER -Version {TAG} -InstallDir $env:TEST_INSTALL_DIR "
                   f"-ReleaseBaseUrl '{self.server.url}' {path_option} {' '.join(args)} }} }} "
                   "catch { [Console]::Error.WriteLine($_.Exception.Message); exit 1 }")
        return subprocess.run(["pwsh", "-NoProfile", "-NonInteractive", "-Command", command],
                              env=env, capture_output=True, text=True, encoding="utf-8", check=False, timeout=120)

    def assert_linked(self):
        self.assertTrue(os.path.samefile(self.pandoc, self.weavon))

    def downloads(self):
        return len(self.server.server.paths)

    def test_relative_directory_with_spaces_and_punctuation(self):
        self.bin = Path("文 [1] it's here")
        result = self.run_installer("-AsPandoc", shims="Set-Location -LiteralPath $env:TEST_WORK;")
        self.assertEqual(result.returncode, 0, result.stderr)
        installed = self.temp / self.bin / "weavon.exe"
        assert_reported_install_path(self, result.stdout, installed, self.bin.name)
        self.assertTrue(os.path.samefile(installed, installed.with_name("pandoc.exe")))

    def test_upgrade_preserves_a_directory_named_weavon_exe(self):
        self.weavon.mkdir(parents=True)
        for args in ([], ["-Uninstall"]):
            result = self.run_installer(*args)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(f"{self.weavon} is a folder", result.stderr)
            self.assertTrue(self.weavon.is_dir())
            self.assertEqual(self.downloads(), 0)

    def test_upgrade_and_uninstall_preserve_unrelated_files(self):
        self.bin.mkdir()
        notes = self.bin / "weavon.exe.old-notes"
        for args in ([], ["-Uninstall"], ["-Uninstall"]):
            notes.write_bytes(b"notes")
            result = self.run_installer(*args)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(notes.read_bytes(), b"notes")

    @unittest.skipIf(os.name == "nt", "the failing executable is a shell script, I-SETUP-04")
    def test_upgrade_rolls_back_if_the_installed_program_fails(self):
        binary = b'#!/bin/sh\ncase "$0" in */bin/weavon.exe) exit 1 ;; esac\necho weavon\n'
        write_windows_release(self.temp / "release", binary)
        self.bin.mkdir()
        self.weavon.write_bytes(b"previous")
        result = self.run_installer()
        self.assertEqual(result.returncode, 1)
        self.assertIn("failed to run", result.stderr)
        self.assertEqual(self.weavon.read_bytes(), b"previous")

    def test_upgrade_rolls_back_after_a_failed_move(self):
        self.bin.mkdir()
        self.weavon.write_bytes(b"previous")
        shims = ("function Move-Item { if ($args -like '*.weavon.install.*') { throw 'disk full' }; "
                 "Microsoft.PowerShell.Management\\Move-Item @args }")
        result = self.run_installer(shims=shims)
        self.assertEqual(result.returncode, 1)
        self.assertIn("disk full", result.stderr)
        self.assertEqual(list(self.bin.iterdir()), [self.weavon])
        self.assertEqual(self.weavon.read_bytes(), b"previous")

    def test_upgrade_rolls_back_after_a_failed_link(self):
        self.bin.mkdir()
        self.weavon.write_bytes(b"previous")
        os.link(self.weavon, self.pandoc)
        result = self.run_installer(shims=self.link_failure())
        self.assertEqual(result.returncode, 1)
        self.assertIn("disk full", result.stderr)
        self.assertEqual(set(self.bin.iterdir()), {self.pandoc, self.weavon})
        self.assert_linked()
        self.assertEqual(self.weavon.read_bytes(), b"previous")

    def test_install_dir_with_a_semicolon_stays_out_of_path(self):
        self.bin = self.temp / "semi;colon"
        result = self.run_installer(path_option="", shims="function Get-Item { throw 'unexpected PATH edit' }")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue((self.bin / "weavon.exe").exists())
        self.assertIn("PATH", result.stdout)

    def test_failed_checksum_and_missing_download_preserve_the_program(self):
        self.bin.mkdir()
        self.weavon.write_bytes(b"previous")
        checksum = next((self.temp / "release").rglob("*.sha256"))
        checksum.write_text("0" * 64)
        for message in ("checksum", "could not download"):
            result = self.run_installer()
            self.assertEqual(result.returncode, 1)
            self.assertIn(message, result.stderr)
            self.assertEqual(self.weavon.read_bytes(), b"previous")
            self.assertEqual(list(self.temp.glob("weavon-install-*")), [])
            checksum.unlink(missing_ok=True)

    def test_as_pandoc_links_and_a_second_run_keeps_the_link(self):
        made = self.run_installer("-AsPandoc")
        self.assertEqual(made.returncode, 0, made.stderr)
        self.assertIn(f"made {self.pandoc} (drop-in mode)", made.stdout)
        self.assert_linked()
        again = self.run_installer()
        self.assertEqual(again.returncode, 0, again.stderr)
        self.assert_linked()
        self.assertFalse(self.saved.exists())
        removed = self.run_installer("-Uninstall")
        self.assertEqual(removed.returncode, 0, removed.stderr)
        self.assertIn(f"removed {self.pandoc}", removed.stdout)
        self.assertFalse(self.bin.exists(), "-Uninstall removes the empty folder")

    @unittest.skipUnless(os.name == "nt", "I-SETUP-01. The user PATH test needs Windows.")
    def test_the_variable_for_the_path_changes_no_path(self):
        for value in ("1", "true", "yes"):
            with self.subTest(value=value):
                result = self.run_installer(shims=f"$env:WEAVON_NO_MODIFY_PATH = '{value}';", path_option="")
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertFalse((self.bin / ".weavon-path-owned").exists())
                self.assertNotIn("to your user PATH", result.stdout)

    def test_another_pandoc_is_refused_saved_and_restored(self):
        self.bin.mkdir()
        self.pandoc.write_bytes(OTHER_PANDOC)
        refused = self.run_installer("-AsPandoc")
        self.assertEqual(refused.returncode, 1)
        self.assertIn(f"{self.pandoc} exists and is not a copy of weavon.exe. Weavon changed "
                      f"nothing. Run the installer again with -Force to rename it to "
                      f"{self.saved}", refused.stderr)
        self.assertEqual(self.pandoc.read_bytes(), OTHER_PANDOC)
        self.assertFalse(self.weavon.exists())
        self.assertEqual(self.downloads(), 0, "a refusal comes before the download")

        forced = self.run_installer("-AsPandoc", "-Force")
        self.assertEqual(forced.returncode, 0, forced.stderr)
        self.assertIn(f"saved the old {self.pandoc} as {self.saved} (-Force)", forced.stdout)
        self.assertEqual(self.saved.read_bytes(), OTHER_PANDOC)
        self.assert_linked()
        again = self.run_installer("-AsPandoc", "-Force")
        self.assertEqual(again.returncode, 0, again.stderr)
        self.assertNotIn("saved the old", again.stdout)
        self.assertEqual(self.saved.read_bytes(), OTHER_PANDOC)
        self.assert_linked()

        restored = self.run_installer("-Uninstall")
        self.assertEqual(restored.returncode, 0, restored.stderr)
        self.assertIn(f"restored {self.pandoc} from {self.saved}", restored.stdout)
        self.assertEqual(self.pandoc.read_bytes(), OTHER_PANDOC)
        self.assertFalse(self.saved.exists())
        self.assertFalse(self.weavon.exists())
        self.assertEqual(sorted(p.name for p in self.bin.iterdir()), ["pandoc.exe"])

    def test_a_taken_saved_name_or_a_folder_changes_nothing(self):
        self.bin.mkdir()
        self.pandoc.write_bytes(OTHER_PANDOC)
        self.saved.write_bytes(b"older program")
        taken = self.run_installer("-AsPandoc", "-Force")
        self.assertEqual(taken.returncode, 1)
        self.assertIn(f"{self.saved} already exists. Weavon changed nothing.", taken.stderr)
        self.assertEqual(self.pandoc.read_bytes(), OTHER_PANDOC)
        self.assertEqual(self.saved.read_bytes(), b"older program")
        self.assertFalse(self.weavon.exists())

        plain = self.run_installer()
        self.assertEqual(plain.returncode, 0, plain.stderr)
        kept = self.run_installer("-Uninstall")
        self.assertEqual(kept.returncode, 0, kept.stderr)
        self.assertIn(f"kept {self.pandoc}, because it is not a copy of weavon.exe", kept.stdout)
        self.assertIn(f"kept {self.saved}, because {self.pandoc} exists", kept.stdout)
        self.assertEqual(self.pandoc.read_bytes(), OTHER_PANDOC)
        self.assertEqual(self.saved.read_bytes(), b"older program")

        self.pandoc.unlink()
        self.saved.unlink()
        self.pandoc.mkdir()
        folder = self.run_installer("-AsPandoc", "-Force")
        self.assertEqual(folder.returncode, 1)
        self.assertIn(f"{self.pandoc} is a folder.", folder.stderr)
        self.assertTrue(self.pandoc.is_dir())
        self.assertFalse(self.weavon.exists())
        self.assertEqual(self.downloads(), 2, "only the plain install downloads")

    def link_failure(self):
        return ("function New-Item { if ($args -contains 'HardLink') { throw 'no link' }; "
                 "Microsoft.PowerShell.Management\\New-Item @args } "
                 "function Copy-Item { if ($args -like '*pandoc.exe') { throw 'disk full' }; "
                 "Microsoft.PowerShell.Management\\Copy-Item @args }")

    def test_a_failed_link_puts_the_saved_program_back(self):
        self.bin.mkdir()
        self.pandoc.write_bytes(OTHER_PANDOC)
        broken = self.run_installer("-AsPandoc", "-Force", shims=self.link_failure())
        self.assertEqual(broken.returncode, 1)
        self.assertIn(f"put the old {self.pandoc} back", broken.stdout)
        self.assertIn(f"could not make {self.pandoc}. disk full", broken.stderr)
        self.assertFalse(self.weavon.exists())
        self.assertEqual(self.pandoc.read_bytes(), OTHER_PANDOC)
        self.assertFalse(self.saved.exists())


class ReleaseNamesTest(unittest.TestCase):
    """The installers, the workflow and the binstall metadata use the same names."""

    @classmethod
    def setUpClass(cls):
        cls.release = RELEASE.read_text()
        cls.sh = INSTALL_SH.read_text()
        cls.ps1 = INSTALL_PS1.read_text()
        cls.manifest = CLI_MANIFEST.read_text()
        cls.targets = set(re.findall(r"^\s*- target: (\S+)$", cls.release, re.MULTILINE))

    def powershell(self):
        pwsh = shutil.which("pwsh") or shutil.which("powershell")
        if pwsh is None:
            self.skipTest("PowerShell is not installed")
        return pwsh

    def test_the_workflow_builds_each_target_and_publishes_checksums(self):
        self.assertEqual(self.targets, {
            "aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-unknown-linux-gnu",
            "aarch64-unknown-linux-gnu", "x86_64-unknown-linux-musl",
            "aarch64-unknown-linux-musl", "x86_64-pc-windows-msvc",
        })
        self.assertIn('name="weavon-${GITHUB_REF_NAME}-$TARGET"', self.release)
        self.assertIn('archive="$name.zip"', self.release)
        self.assertIn('archive="$name.tar.gz"', self.release)
        self.assertIn('sha256sum "$archive" > "$archive.sha256"', self.release)
        self.assertIn('cp "target/$TARGET/dist/$binary" "$name/"', self.release)
        self.assertIn("SHA256SUMS.txt", self.release)
        self.assertIn('python -B tools/measure/dist_build.py build --target "$TARGET"', self.release)
        self.assertNotIn("profile.dist.inherits", self.release)

    def test_install_sh_uses_the_release_names(self):
        self.assertIn('base_url="${WEAVON_RELEASE_BASE_URL:-$REPO_URL/releases/download}"',
                      self.sh)
        self.assertIn('REPO_URL="https://github.com/weavon/weavon"', self.sh)
        self.assertIn('archive="weavon-$tag-$target.tar.gz"', self.sh)
        self.assertIn('url="$base_url/$tag/$archive"', self.sh)
        self.assertIn('"$url.sha256"', self.sh)
        self.assertIn('binary="$work/unpacked/weavon-$tag-$target/weavon"', self.sh)
        unix = {t for t in self.targets if "windows" not in t}
        detected = {f"{arch}-{system}" for arch in ("aarch64", "x86_64")
                    for system in ("apple-darwin", "unknown-linux-gnu", "unknown-linux-musl")}
        self.assertEqual(detected, unix)
        for part in ('arch_part="aarch64"', 'arch_part="x86_64"', 'os_part="apple-darwin"',
                     'os_part="unknown-linux-gnu"', 'os_part="unknown-linux-musl"'):
            self.assertIn(part, self.sh)

    def test_install_ps1_uses_the_release_names_and_sha256(self):
        self.assertIn("$Target = 'x86_64-pc-windows-msvc'", self.ps1)
        self.assertIn("x86_64-pc-windows-msvc", self.targets)
        self.assertIn("$RepoUrl = 'https://github.com/weavon/weavon'", self.ps1)
        self.assertIn('$ReleaseBaseUrl = "$RepoUrl/releases/download"', self.ps1)
        self.assertIn('$archive = "weavon-$Tag-$Target.zip"', self.ps1)
        self.assertIn('$url = "$ReleaseBaseUrl/$Tag/$archive"', self.ps1)
        self.assertIn('-Uri "$url.sha256"', self.ps1)
        self.assertIn('Join-Path $unpacked "weavon-$Tag-$Target\\weavon.exe"', self.ps1)
        self.assertIn("Get-FileHash -Algorithm SHA256", self.ps1)
        self.assertIn("-split '\\s+')[0].ToLowerInvariant()", self.ps1)
        self.assertIn("$expected.Length -ne 64 -or $expected -ne $actual", self.ps1)
        self.assertIn("Join-Path $env:LOCALAPPDATA 'Programs\\Weavon\\bin'", self.ps1)
        self.assertNotRegex(self.ps1, r"(?m)^\s*exit\b", "iex must not close the shell")
        for name in ("Version", "InstallDir", "AsPandoc", "Force", "Uninstall", "ReleaseBaseUrl"):
            self.assertRegex(self.ps1, rf"\] \${name}\b")

    def test_install_ps1_reads_each_variable_that_install_sh_reads(self):
        shared = ("WEAVON_VERSION", "WEAVON_INSTALL_DIR", "WEAVON_AS_PANDOC", "WEAVON_NO_MODIFY_PATH",
                  "WEAVON_RELEASE_BASE_URL")
        for name in shared:
            with self.subTest(name=name):
                self.assertIn(f"${{{name}:-", self.sh)
                self.assertIn(f"$env:{name}", self.ps1)

    def test_install_ps1_follows_redirects_itself(self):
        self.assertNotRegex(self.ps1, r"(?m)^[^#\n]*Invoke-(WebRequest|RestMethod)")
        self.assertIn("AllowAutoRedirect = $false", self.ps1)
        self.assertEqual(self.ps1.count("GetResponse()"), 1, "each download must use one function")

    def test_install_ps1_refuses_a_redirect_that_leaves_https(self):
        pwsh = self.powershell()
        function = re.search(r"(?ms)^    function Resolve-Redirect\b.*?^    }\n", self.ps1)
        self.assertIsNotNone(function, "install.ps1 needs Resolve-Redirect")
        cases = (
            ("https://example.org/a/b", "https://objects.example.org/c", "https://objects.example.org/c"),
            ("https://example.org/a/b", "/c", "https://example.org/c"),
            ("https://example.org/a/b", "c", "https://example.org/a/c"),
            ("https://example.org/a/b", "//objects.example.org/c", "https://objects.example.org/c"),
            ("http://127.0.0.1/a", "http://127.0.0.1/b", "http://127.0.0.1/b"),
            ("https://example.org/a/b", "http://example.org/c", "refused"),
            ("https://example.org/a/b", "HTTP://example.org/c", "refused"),
            ("https://example.org/a/b", "ftp://example.org/c", "refused"),
        )
        calls = "\n".join(f"try {{ (Resolve-Redirect '{base}' '{location}').AbsoluteUri }} catch {{ 'refused' }}"
                          for base, location, _ in cases)
        with tempfile.TemporaryDirectory(prefix="weavon-ps1-") as home:
            result = subprocess.run([pwsh, "-NoProfile", "-Command", function[0] + calls], env=pwsh_env(home),
                                    capture_output=True, text=True, encoding="utf-8", check=False, timeout=120)
        self.assertEqual(result.stdout.split(), [expected for _, _, expected in cases], result.stderr)

    def test_install_ps1_parses(self):
        pwsh = self.powershell()
        script = ("$errors = $null; [void][System.Management.Automation.Language.Parser]::"
                  f"ParseFile('{INSTALL_PS1}', [ref]$null, [ref]$errors); "
                  "if ($errors) { $errors | ForEach-Object { $_.ToString() }; exit 1 }")
        with tempfile.TemporaryDirectory(prefix="weavon-ps1-") as home:
            result = subprocess.run([pwsh, "-NoProfile", "-Command", script], env=pwsh_env(home),
                                    capture_output=True, text=True, encoding="utf-8", check=False)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_binstall_metadata_matches_the_release(self):
        archive = "weavon-v{ version }-{ target }"
        self.assertIn(f'pkg-url = "{{ repo }}/releases/download/v{{ version }}/{archive}.tar.gz"',
                      self.manifest)
        self.assertIn(f'bin-dir = "{archive}/{{ bin }}{{ binary-ext }}"', self.manifest)
        self.assertIn('pkg-fmt = "tgz"', self.manifest)
        windows = self.manifest.split("[package.metadata.binstall.overrides.x86_64-pc-windows-msvc]")
        self.assertEqual(len(windows), 2)
        self.assertIn(f'pkg-url = "{{ repo }}/releases/download/v{{ version }}/{archive}.zip"',
                      windows[1])
        self.assertIn('pkg-fmt = "zip"', windows[1])


WINDOWS_ARCHIVE = "ARCHIVE.zip"


def readme_archive_checks() -> dict[str, list[str]]:
    """The archive check command of the README for each host, keyed by `platform.system()`."""
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    unix = re.findall(r"`((?:sha256sum|shasum -a 256) --check --ignore-missing SHA256SUMS\.txt)`", readme)
    windows = re.findall(r"```powershell\n(.*Get-FileHash.*)\n```", readme)
    if len(unix) != 2 or len(windows) != 1:
        raise AssertionError(f"the README must give one archive check for each of Linux, macOS and Windows, not {unix + windows}")
    linux, macos = sorted(unix, key=lambda command: command.startswith("shasum"))
    return {
        "Linux": shlex.split(linux),
        "Darwin": shlex.split(macos),
        "Windows": ["powershell", "-NoProfile", "-NonInteractive", "-Command", windows[0]],
    }


class ReadmeArchiveCheckTest(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.folder)
        names = [f"weavon-{TAG}-{target}" for target in ("aarch64-apple-darwin.tar.gz", "x86_64-pc-windows-msvc.zip")]
        rows = [f"{hashlib.sha256(name.encode()).hexdigest()}  {name}\n" for name in names]
        (self.folder / "SHA256SUMS.txt").write_text("".join(rows), encoding="utf-8")
        self.archive = self.folder / names[1]
        self.archive.write_bytes(names[1].encode())

    def check(self, matches: bool):
        system = platform.system()
        command = readme_archive_checks().get(system)
        self.assertIsNotNone(command, f"the README gives no archive check for {system}")
        if system == "Linux":
            version = subprocess.run(["sha256sum", "--version"], capture_output=True, text=True).stdout
            self.assertRegex(version, r"^sha256sum \((GNU|uutils) coreutils\) ")
        env = None
        if system == "Windows":
            command = [*command[:-1], command[-1].replace(WINDOWS_ARCHIVE, self.archive.name)]
            # PowerShell 7 puts its own modules first in PSModulePath, and Windows PowerShell cannot load them.
            env = {key: value for key, value in os.environ.items() if key.upper() != "PSMODULEPATH"}
        result = subprocess.run(command, cwd=self.folder, capture_output=True, text=True, encoding="utf-8", env=env)
        if system == "Windows":
            self.assertEqual((result.returncode, result.stderr), (0, ""))
            self.assertEqual(result.stdout.strip(), str(matches))
        elif matches:
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual(result.stdout, f"{self.archive.name}: OK\n")
        else:
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(f"{self.archive.name}: FAILED", result.stdout)

    def test_the_readme_gives_one_command_for_each_host(self):
        checks = readme_archive_checks()
        self.assertEqual(checks["Linux"], ["sha256sum", "--check", "--ignore-missing", "SHA256SUMS.txt"])
        self.assertEqual(checks["Darwin"], ["shasum", "-a", "256", "--check", "--ignore-missing", "SHA256SUMS.txt"])
        self.assertEqual(checks["Windows"][-1],
                         f"$f = '{WINDOWS_ARCHIVE}'; \"$((Get-FileHash $f).Hash)  $f\" -in (Get-Content SHA256SUMS.txt)")

    def test_the_host_command_accepts_the_downloaded_archive(self):
        self.check(matches=True)

    def test_the_host_command_rejects_a_changed_archive(self):
        with self.archive.open("ab") as stream:
            stream.write(b"x")
        self.check(matches=False)


class ReportedInstallPathTest(unittest.TestCase):
    """Reported install path verification handles aliased temp roots without hiding path bugs."""

    def setUp(self):
        self.temp = Path(tempfile.mkdtemp(prefix="weavon-reported-path-")).resolve()
        self.addCleanup(shutil.rmtree, self.temp, ignore_errors=True)
        self.dir_name = "文 [1] it's here"
        self.real_root = self.temp / "runneradmin"
        self.installed = self.real_root / self.dir_name / "weavon.exe"
        self.installed.parent.mkdir(parents=True)
        self.installed.write_bytes(b"weavon")

    def test_accepts_canonical_stdout_against_aliased_root(self):
        version = TAG.lstrip("v")
        stdout = (
            f"weavon: installing weavon {TAG} for x86_64-pc-windows-msvc\r\n"
            f"weavon: installed weavon {version} (compatible with Pandoc {version}) to {self.installed}\r\n"
        )
        alias_root = self.temp / "RUNNER~1"
        try:
            alias_root.symlink_to(self.real_root, target_is_directory=True)
        except OSError:
            alias_root = self.real_root
        aliased_installed = alias_root / self.dir_name / "weavon.exe"
        if alias_root != self.real_root:
            self.assertNotIn(str(aliased_installed), stdout)
        assert_reported_install_path(self, stdout, aliased_installed, self.dir_name)

    def test_rejects_wrong_file_dropped_directory_or_missing_line(self):
        version = TAG.lstrip("v")
        other = self.real_root / self.dir_name / "other.exe"
        other.write_bytes(b"other")
        with self.assertRaises(AssertionError):
            assert_reported_install_path(
                self,
                f"weavon: installed weavon {version} to {other}\n",
                self.installed,
                self.dir_name,
            )

        dropped_dir = self.real_root / "plain" / "weavon.exe"
        dropped_dir.parent.mkdir(parents=True)
        os.link(self.installed, dropped_dir)
        with self.assertRaises(AssertionError):
            assert_reported_install_path(
                self,
                f"weavon: installed weavon {version} to {dropped_dir}\n",
                self.installed,
                self.dir_name,
            )

        with self.assertRaises(AssertionError):
            assert_reported_install_path(self, "weavon: checked the SHA-256 checksum\n", self.installed, self.dir_name)


if __name__ == "__main__":
    unittest.main()
