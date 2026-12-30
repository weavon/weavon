"""Stream only the pinned development manuscripts and bibliography files."""
import hashlib
import json
from pathlib import Path
import sys
import tarfile


def require(condition):
    if not condition:
        raise ValueError("corpus pin or clearance mismatch")


def send(data, kind):
    sys.stdout.buffer.write(kind + len(data).to_bytes(8, "big") + data)


raw = Path(sys.argv[1]).read_bytes()
require(hashlib.sha256(raw).hexdigest() == "aa870aa38fd1dbd9540c994178cf4379fb720b5d6e403c9889720344eed494a2")
manifest = json.loads(raw)
files = archives = members = 0
for key in manifest["shipping_verified"]["dev"]:
    item = manifest["files"][key]
    if "GC03" not in item["gc"]:
        continue
    require(item["split"] == "dev" and item["status"] == "ACTIVE")
    require(item["licence"] in {"CC-BY-4.0", "CC0-1.0"})
    root, name = key.split("/", 1)
    path = Path(manifest["roots"][root]) / name
    require(path.stat().st_size == item["bytes"])
    with path.open("rb") as stream:
        require(hashlib.file_digest(stream, "sha256").hexdigest() == item["sha256"])
        files += 1
        if key.endswith(".bib"):
            stream.seek(0)
            send(stream.read(), b"B")
        if not key.endswith(".tar.gz"):
            continue
        stream.seek(0)
        archives += 1
        allowed = manifest["features"][key]["tex_members"]
        pins = {m["name"]: m for m in allowed}
        require(len(pins) == len(allowed) and len(pins) > 0)
        with tarfile.open(fileobj=stream, mode="r:gz") as archive:
            for member in archive:
                if member.name not in pins:
                    continue
                pin = pins.pop(member.name)
                require(member.isfile() and member.size == pin["bytes"])
                with archive.extractfile(member) as payload:
                    data = payload.read()
                require(hashlib.sha256(data).hexdigest() == pin["sha256"])
                send(data, b"T")
                members += 1
        require(not pins)
require((files, archives, members) == (58, 43, 116))
print(f"pinned={files} archives={archives} members={members}", file=sys.stderr)
