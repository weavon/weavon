#!/usr/bin/env python3
"""A one-job peer with an independent frame reader and deterministic replies."""
import hashlib
import json
import os
import select
import struct
import sys
import time


def encode(value):
    return json.dumps(value, separators=(",", ":")).encode()


def digest(data):
    return hashlib.sha256(data).hexdigest()


def receive():
    h, n = struct.unpack("<IQ", sys.stdin.buffer.read(12))
    assert 0 < h <= 4096 and n <= 256 << 20
    header = json.loads(sys.stdin.buffer.read(h))
    body = sys.stdin.buffer.read(n)
    assert len(body) == n
    with open("../events", "ab") as events:
        events.write(encode([peer, header, n, digest(body)]) + b"\n")
    return header, body


def send(header, body=b""):
    raw = encode(header)
    sys.stdout.buffer.write(struct.pack("<IQ", len(raw), len(body)) + raw + body)
    sys.stdout.buffer.flush()


def fail(reason):
    send(dict(t="fail", id=1, code=reason))
    sys.exit(0)


def unpack_records(data):
    result = {}
    while data:
        key = data[:32].hex()
        size, = struct.unpack("<I", data[32:36])
        assert not result or key > max(result)
        result[key] = data[36:36 + size]
        assert len(result[key]) == size
        data = data[36 + size:]
    return result


def brotli(body):
    if mode == "limit":
        fail("limit")
    if len(body) < 5 or body[-1] != 3 or int.from_bytes(body[:3], "little") != 0x80000b | (len(body) - 5) << 7:
        fail("invalid")
    decoded = body[3:-1]
    return decoded[:-1] + b"!" if mode == "substitute" else decoded


def glyphs(pdf, records, meta):
    import re
    expected = {}
    for data in re.findall(rb"/BrotliDecode[^\n]+\nstream\n([a-f0-9]+)>", pdf):
        stage = bytes.fromhex(data.decode())
        expected[digest(stage)] = brotli(stage)
    if records != expected:
        fail("invalid")
    assert meta["policy_sha256"] == digest(b"policy")
    assert meta["references_sha256"] == digest(b"references")
    mapping = re.search(rb"<41> <([0-9A-F]{4})>", pdf)
    mapped = chr(int(mapping[1], 16)) if mapping else "A"
    spoof = mapped != "A"
    inventory = [dict(occurrence_id="g0", code="41", text=mapped),
                 dict(occurrence_id="g1", code="42", text="B")]
    inputs = dict(source_pdf=pdf, text_show_inventory=encode(inventory), references=b"references", normalization=b"policy")
    pins = {k: digest(v) for k, v in inputs.items()}
    evidence = dict(schema="weavon.glyph_evidence", schema_version="1.0", **pins,
                    glyphs=[dict(outline_sha256=digest(b"outline"), distances=[[0, 1, 2, 3]])],
                    occurrences=[dict(occurrence_id="g0", glyph=0), dict(occurrence_id="g1", unavailable="type3_font")])
    if mode == "distance":
        evidence["glyphs"][0]["distances"][0][0] = 1001
    if mode == "verdict":
        evidence["occurrences"][1]["extra"] = [{"checker_verdict": True}]
    data = encode(evidence)
    inputs["glyph_evidence"] = data
    files = [dict(artifact_id=k, role=k, byte_size=len(v), digest_sha256=digest(v)) for k, v in inputs.items()]
    binding = dict(kind="digest_binding", proof_profile="pdf.glyph-v1", artifact_schema="weavon.glyph_evidence",
                   artifact_bytes=len(data), artifact_digest_sha256=digest(data),
                   bound_digests=[dict(label=k, digest_sha256=digest(v)) for k, v in inputs.items()])
    cert = dict(schema="weavon.certificate", schema_version="1.1", certificate_id="cert_" + digest(data)[:32],
                claim="glyph_mapping_evidence", producer="fixture", checker_version="1.0.0",
                inputs=files[:-1], output=files[-1], evidence=binding,
                policy=dict(policy_id="pdf.glyph_policy_v1", policy_version="1.0.0", policy_digest_sha256=pins["normalization"]),
                revision=dict(revision_id="pdf", source_tree_digest_sha256=digest(encode(dict(source_pdf=digest(pdf))))),
                coverage=dict(unit="glyph", total=2, covered=1, applicability="applicable",
                              population_source="text_show_inventory", population_digest=pins["text_show_inventory"]))
    if mode == "coverage":
        cert["coverage"]["total"] = 1
    if mode == "profile":
        binding["proof_profile"] = "pdf.glyph-v2"
    if mode == "pin":
        binding["bound_digests"][1]["digest_sha256"] = "0" * 64
    if mode == "mapping":
        inventory[0]["text"] = "changed"
    if mode == "foreign":
        cert["revision"]["source_tree_digest_sha256"] = "0" * 64
    findings = [dict(rule="GLYPH-MAPPING-MISMATCH", occurrence_id="g0")] if spoof else []
    return dict(certificate=cert, evidence=evidence, findings=findings, inventory=inventory)


def invoice(xml, records, meta):
    config = json.loads(os.environ["WEAVON_PRESS_CONFIG"])["invoice"]
    assert meta == {key: config[key] for key in ("scenario", "closure_sha256", "closure_bytes")}
    assert all(k == digest(v) for k, v in records.items())
    names = json.loads(records.pop(meta["closure_sha256"]))
    assert set(names.values()) == records.keys()
    assert all(stage["member"] in names for stage in config["stages"])
    assert xml.startswith(b"<") and len(xml) <= 16 << 20
    assert job["bytes"] == (16 << 20) + meta["closure_bytes"]
    if b"<!DOCTYPE" in xml or b"<!ENTITY" in xml:
        return [dict(disposition="incomplete", code="E_XML_UNSAFE")]
    report = {k: v for k, v in config.items() if k != "closure_bytes"}
    report.update(disposition="accepted", policy="applicable", outer_sha256=digest(xml),
                  xml_sha256=digest(xml), xmp_sha256=None, errors=[], warnings=[], info=[])
    for stage in report["stages"]:
        stage.setdefault("phase", None)
        stage["outcome"] = "Passed"
    def result(rule):
        return dict(stage=1, rule=rule, location="/Invoice")
    if config["profile"] == "XRECHNUNG":
        report["info"] = [result("CII-SR-475"), result("CII-SR-476")]
        if b"error" in xml:
            report["errors"] = [result("CII-SR-465"), result("CII-SR-466")]
    if b"wrong-profile" in xml:
        report["errors"].append(result("FX-PROFILE-MISMATCH"))
    if report["errors"]:
        report["disposition"] = "rejected"
        report["stages"][1]["outcome"] = "Failed"
    if mode == "stages":
        report["stages"].reverse()
    if mode.startswith("stale-"):
        report[mode[6:]] = "stale"
    if mode == "severity":
        report["warnings"] = report.pop("info")
        report["info"] = []
    return [report]


peer = os.path.basename(sys.argv[0]).split("-")[-1]
mode = "FIXTURE_MODE"
assert os.getenv("WEAVON_COMPANION_CHILD") == "1"
assert not os.getenv("WEAVON_PACK_ROOT_KEY") and not os.getenv("WEAVON_PACK_PATH")
hello, empty = receive()
assert hello["t"] == "hello" and not empty
assert not select.select([sys.stdin], [], [], 0)[0]
ready = dict(t="ready", protocol="companion-ipc-v1", name=peer, version="1.0.0", ops=hello["ops"])
if mode == "version":
    ready["version"] = "9.0.0"
if mode == "operation":
    ready["ops"] = {"chart.extract": 1}
if mode == "protocol":
    ready["protocol"] = "other"
if mode == "nested":
    ready = {"t": "job"}
if mode == "oversized":
    sys.stdout.buffer.write(struct.pack("<IQ", 4097, 0))
    sys.exit(0)
if mode == "truncated":
    sys.stdout.buffer.write(struct.pack("<IQ", 4, 0) + b"{")
    sys.exit(0)
send(ready)
if mode in ("version", "operation", "protocol", "nested"):
    assert not sys.stdin.buffer.read()
    sys.exit(0)
job, body = receive()
assert job["id"] == job["schema"] == 1 and job["op"] in hello["ops"]
assert len(body) <= job["bytes"] and job["ms"] > 0 and job["steps"] > 0
if mode == "late":
    time.sleep(30)
if mode == "cancel":
    fail("cancelled")
if mode == "nested-reply":
    send({"t": "job"})
    sys.exit(0)
op, meta = job["op"], job["meta"]
if op == "pdf.brotli":
    assert meta == {}
    result = brotli(body)
else:
    result = dict(op=op, schema=1, input_sha256=digest(body))
    if op == "pdf.glyphs":
        n = len(body) - meta["transcript_bytes"]
        records = unpack_records(body[n:])
        result["glyphs"] = [glyphs(body[:n], records, meta)]
    elif op == "invoice.xml":
        n = len(body) - meta["closure_bytes"]
        records = unpack_records(body[n:])
        result["findings"] = invoice(body[:n], records, meta)
    else:
        result[{"current.consolidate": "amendments", "chart.extract": "panels", "report.rollover": "edits",
                "ixbrl.check": "relationships", "xlsx.calculate": "cells"}[op]] = [{"fixture": op}]
    if mode == "digest":
        result["input_sha256"] = "0" * 64
    result = encode(result)
send(dict(t="done", id=1, bytes_used=len(result), steps_used=job["steps"] + 1 if mode == "grant" else 1), result)
if mode == "extra":
    send(ready)
