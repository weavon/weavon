"""Makes the bags of the tests with the reference program bagit.py.

Usage: python make_bag.py FOLDER, in an environment with bagit 1.9.0.
"""

import calendar
import pathlib
import sys
import tarfile
import tempfile
import zipfile

import bagit

DATE = (2026, 12, 22, 8, 30, 0)


def without_owner(entry: tarfile.TarInfo) -> tarfile.TarInfo:
    entry.uid = entry.gid = 0
    entry.uname = entry.gname = ""
    entry.mtime = calendar.timegm(DATE)
    return entry


def main(folder: pathlib.Path) -> None:
    with tempfile.TemporaryDirectory() as root:
        bag = pathlib.Path(root) / "matter-12"
        (bag / "notes").mkdir(parents=True)
        (bag / "report.txt").write_bytes(b"The report.\n" * 40)
        (bag / "notes" / "café 100%.txt").write_bytes(b"A note.\n")
        info = {"Source-Organization": "Example Archive", "External-Identifier": "Matter 12"}
        info["Bagging-Date"] = "2026-12-22"
        bagit.make_bag(str(bag), info, checksums=["sha256", "sha512"])
        paths = sorted(path for path in bag.rglob("*") if path.is_file())
        with zipfile.ZipFile(folder / "bag.zip", "w") as archive:
            for path in paths:
                name = str(path.relative_to(root))
                entry = zipfile.ZipInfo(name, DATE)
                entry.compress_type = zipfile.ZIP_DEFLATED
                archive.writestr(entry, path.read_bytes())
        with tarfile.open(folder / "bag.tar.gz", "w:gz") as archive:
            archive.add(bag, bag.name, filter=without_owner)


main(pathlib.Path(sys.argv[1]).resolve())
