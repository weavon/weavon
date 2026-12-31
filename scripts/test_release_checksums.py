"""Tests of the release-assets gate check on a release folder like the one of release.yml."""

from __future__ import annotations

import hashlib
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import release_checksums  # noqa: E402
import workflow_yaml  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
WORKFLOW = ROOT / ".github/workflows/release.yml"
GATE = ROOT / "scripts/gate.py"
TAG = "v0.3.1"


def release_step(name: str, job: str = "verify-assets") -> str:
    steps = workflow_yaml.loads(WORKFLOW.read_text(encoding="utf-8"))["jobs"][job]["steps"]
    return next(step["run"] for step in steps if step.get("name") == name)


class ReleaseAssetsTest(unittest.TestCase):
    def setUp(self):
        self.temp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.temp)
        self.folder = self.temp / "artifacts"
        self.folder.mkdir()
        self.expected = release_checksums.expected_assets(TAG, release_checksums.release_targets(WORKFLOW))
        for name in self.expected:
            (self.folder / name).write_bytes(f"the bytes of {name}\n".encode())
            self.write_sidecar(name)

    def write_sidecar(self, name: str) -> None:
        digest = hashlib.sha256((self.folder / name).read_bytes()).hexdigest()
        # sha256sum on Windows can write the binary-mode `*` and a CRLF line end.
        row = f"{digest} *{name}\r\n" if name.endswith(".zip") else f"{digest}  {name}\n"
        (self.folder / f"{name}.sha256").write_bytes(row.encode())

    def write_sums(self) -> None:
        rows = []
        for sidecar in sorted(self.folder.glob("*.sha256")):
            digest, name = sidecar.read_text(encoding="utf-8").split()
            rows.append(f"{digest}  {name.removeprefix('*')}\n")
        (self.folder / "SHA256SUMS.txt").write_text("".join(rows), encoding="utf-8")

    def combine(self) -> None:
        self.assertIsNotNone(shutil.which("bash"), "the combine step of release.yml needs bash")
        subprocess.run(["bash", "-e", "-c", release_step("Combine the checksums")], cwd=self.temp,
                       check=True, capture_output=True)

    def gate(self) -> subprocess.CompletedProcess[str]:
        return subprocess.run([sys.executable, "-B", str(GATE), "--profile", "release-assets", "--tag", TAG,
                               "--assets", str(self.folder)], capture_output=True, text=True)

    def problems(self) -> list[str]:
        return release_checksums.check_release_folder(self.folder, self.expected)[1]

    def test_the_build_matrix_makes_16_assets(self):
        self.assertEqual(len(self.expected), 16)
        self.assertIn(f"weavon-{TAG}-x86_64-pc-windows-msvc.zip", self.expected)
        self.assertIn(f"weavon-c-{TAG}-aarch64-apple-darwin.tar.gz", self.expected)
        self.assertNotIn(f"weavon-c-{TAG}-x86_64-unknown-linux-musl.tar.gz", self.expected)
        self.assertIn(f"weavon-{TAG}-aarch64-unknown-linux-gnu.rpm", self.expected)

    def test_a_clean_folder_passes_the_gate(self):
        self.write_sums()
        self.assertEqual(release_checksums.check_release_folder(self.folder, self.expected), (16, []))
        result = self.gate()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("each of the 16 files matches its .sha256 file and SHA256SUMS.txt", result.stdout)

    def test_the_combine_step_writes_one_plain_row_for_each_asset(self):
        self.write_sums()
        expected = (self.folder / "SHA256SUMS.txt").read_bytes().decode().splitlines()
        (self.folder / "SHA256SUMS.txt").unlink()
        self.combine()
        rows = (self.folder / "SHA256SUMS.txt").read_bytes().decode().splitlines()
        self.assertEqual(len(rows), 16)
        self.assertEqual(set(rows), set(expected))
        self.assertEqual(self.gate().returncode, 0)

    def test_a_corrupted_archive_fails_the_gate(self):
        self.write_sums()
        name = f"weavon-{TAG}-x86_64-unknown-linux-gnu.tar.gz"
        with (self.folder / name).open("ab") as stream:
            stream.write(b"x")
        problems = self.problems()
        self.assertEqual(len(problems), 2, problems)
        self.assertRegex(problems[0], rf"^SHA256SUMS.txt gives [0-9a-f]{{64}} for {name}, but the file has ")
        self.assertRegex(problems[1], rf"^{name}.sha256 gives ")
        result = self.gate()
        self.assertEqual(result.returncode, 1)
        self.assertIn("FAIL release-assets: SHA256SUMS.txt gives", result.stdout)

    def test_an_omitted_package_fails_the_gate(self):
        self.write_sums()
        name = f"weavon-{TAG}-x86_64-unknown-linux-gnu.deb"
        (self.folder / name).unlink()
        self.assertEqual(self.problems(), [
            f"{name} is missing",
            f"SHA256SUMS.txt names {name}, which is not in the folder",
            f"{name}.sha256 names no file of the folder",
        ])
        self.assertEqual(self.gate().returncode, 1)

    def test_an_archive_without_a_checksum_fails(self):
        name = f"weavon-c-{TAG}-x86_64-pc-windows-msvc.zip"
        (self.folder / f"{name}.sha256").unlink()
        self.write_sums()
        self.assertEqual(self.problems(), [f"SHA256SUMS.txt has no row for {name}", f"{name}.sha256 is missing"])

    def test_a_file_of_a_different_tag_fails(self):
        name = "weavon-v0.2.0-x86_64-unknown-linux-gnu.tar.gz"
        (self.folder / name).write_bytes(b"old")
        self.write_sidecar(name)
        self.write_sums()
        self.assertEqual(self.problems(), [f"{name} is not a release asset of this tag"])

    def test_a_sidecar_for_a_different_file_fails(self):
        name = f"weavon-{TAG}-aarch64-apple-darwin.tar.gz"
        other = f"weavon-{TAG}-x86_64-apple-darwin.tar.gz"
        (self.folder / f"{name}.sha256").write_bytes((self.folder / f"{other}.sha256").read_bytes())
        self.write_sums()
        problems = self.problems()
        self.assertIn(f"SHA256SUMS.txt names {other} more than once", problems)
        self.assertIn(f"{name}.sha256 must name only {name}, but it names ['{other}']", problems)

    def test_a_row_that_is_not_a_checksum_fails(self):
        self.write_sums()
        with (self.folder / "SHA256SUMS.txt").open("a") as stream:
            stream.write("not a checksum\n")
        self.assertEqual(self.problems(), ["line 17 of SHA256SUMS.txt is not a 'DIGEST  NAME' row ('not a checksum')"])

    def test_no_combined_file_fails(self):
        self.assertEqual(self.problems(), ["SHA256SUMS.txt is missing"])
        self.assertEqual(self.gate().returncode, 1)

    def test_the_gate_needs_the_folder_and_the_tag(self):
        result = subprocess.run([sys.executable, "-B", str(GATE), "--profile", "release-assets"],
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 1)
        self.assertIn("did not run: needs --assets and --tag", result.stderr)


class ReleaseJobOrderTest(unittest.TestCase):
    def test_verify_assets_runs_before_attest_and_release_upload(self):
        jobs = workflow_yaml.loads(WORKFLOW.read_text(encoding="utf-8"))["jobs"]
        verify_steps = jobs["verify-assets"]["steps"]
        names = [step.get("name") for step in verify_steps]
        check = names.index("Check each release file against the checksums")
        self.assertLess(names.index("Combine the checksums"), check)
        self.assertIn("--profile release-assets", verify_steps[check]["run"])
        self.assertIn("--assets artifacts", verify_steps[check]["run"])
        self.assertIn("verify-assets", jobs["attest"]["needs"])
        attest_step = next(
            step
            for step in jobs["attest"]["steps"]
            if str(step.get("uses", "")).startswith("actions/attest-build-provenance@")
        )
        self.assertIn("artifacts/SHA256SUMS.txt", attest_step["with"]["subject-path"])
        self.assertIn("verify-assets", jobs["release"]["needs"])
        self.assertIn("attest", jobs["release"]["needs"])
        release_names = [step.get("name") for step in jobs["release"]["steps"]]
        self.assertIn("Publish the GitHub Release", release_names)

    def test_verify_release_download_checks_checksums_and_builds_attestation_command(self):
        import verify_release_download

        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            archive = folder / f"weavon-{TAG}-aarch64-apple-darwin.tar.gz"
            archive.write_bytes(b"release bytes\n")
            digest = hashlib.sha256(b"release bytes\n").hexdigest()
            sums = folder / "SHA256SUMS.txt"
            sums.write_text(f"{digest}  {archive.name}\n", encoding="utf-8")
            self.assertEqual(verify_release_download.verify_checksum(archive, sums), [])
            archive.write_bytes(b"tampered\n")
            problems = verify_release_download.verify_checksum(archive, sums)
            self.assertEqual(len(problems), 1)
            self.assertIn("SHA256SUMS.txt gives", problems[0])
            self.assertEqual(
                verify_release_download.attestation_command(archive),
                [
                    "gh",
                    "attestation",
                    "verify",
                    "--repo",
                    "weavon/weavon",
                    "--signer-workflow",
                    "weavon/weavon/.github/workflows/release.yml",
                    "--",
                    str(archive),
                ],
            )
            dash_archive = Path("-leading-dash.tar.gz")
            self.assertEqual(
                verify_release_download.attestation_command(dash_archive, repo="org/fork"),
                [
                    "gh",
                    "attestation",
                    "verify",
                    "--repo",
                    "org/fork",
                    "--signer-workflow",
                    "org/fork/.github/workflows/release.yml",
                    "--",
                    "-leading-dash.tar.gz",
                ],
            )


if __name__ == "__main__":
    unittest.main()
