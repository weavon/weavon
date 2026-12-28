"""Shared artifact resolution, HTTP, process, and evidence helpers for verify-weavon."""

from __future__ import annotations

import json
import os
import platform
import re
import shutil
import signal
import socket
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any, NamedTuple


REPO_ROOT = Path(__file__).resolve().parents[4]
sys.path[:0] = [str(REPO_ROOT / "tools"), str(REPO_ROOT / "tools" / "validate")]
from paths import cargo_binary, cargo_target_dir  # noqa: E402
from visual_gate import Page, render  # noqa: E402

RENDER_DPI = 100

SAMPLE_MD = """---
title: Verification Sample
author: Ada Lovelace
---

# Overview

Weavon converts *Markdown* with inline math $E = mc^2$.

## Findings

| Metric | Value |
| --- | --- |
| Parity | 98.50% |

Contact alice@example.com for details.
"""

SAMPLE_MD_V2 = SAMPLE_MD.replace("98.50%", "99.99%")


def dylib_name() -> str:
    sysname = platform.system().lower()
    if sysname == "darwin":
        return "libweavon_c.dylib"
    if sysname == "windows":
        return "weavon_c.dll"
    return "libweavon_c.so"


def atomic_write_json(path: Path, data: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(path.suffix + f".tmp.{os.getpid()}")
    tmp.write_text(json.dumps(data, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    os.replace(tmp, path)


def atomic_write_text(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(path.suffix + f".tmp.{os.getpid()}")
    tmp.write_text(text, encoding="utf-8")
    os.replace(tmp, path)


def free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def _reap_if_child(pid: int) -> bool:
    """Reap pid if it is a finished child of this process. Returns True if reaped."""
    try:
        waited_pid, _ = os.waitpid(pid, os.WNOHANG)
        return waited_pid == pid
    except ChildProcessError:
        return False


def pid_alive(pid: int) -> bool:
    if pid <= 0:
        return False
    if _reap_if_child(pid):
        return False
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def stop_pid(pid: int, timeout_s: float = 3.0) -> str:
    if not pid_alive(pid):
        return "already-exited"
    try:
        os.kill(pid, signal.SIGTERM)
    except ProcessLookupError:
        return "already-exited"
    deadline = time.time() + timeout_s
    while time.time() < deadline:
        if not pid_alive(pid):
            return "terminated"
        time.sleep(0.05)
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        return "terminated"
    deadline = time.time() + 1.0
    while time.time() < deadline:
        if not pid_alive(pid):
            return "killed"
        time.sleep(0.05)
    return "still-running"


def resolve_paths(bin_arg: str | None, lib_arg: str | None, wasm_arg: str | None) -> dict[str, Path | None]:
    bin_candidates: list[Path] = []
    if bin_arg:
        bin_candidates.append(Path(bin_arg))
    elif os.environ.get("WEAVON_BIN"):
        bin_candidates.append(Path(os.environ["WEAVON_BIN"]))
    else:
        bin_candidates.extend([
            cargo_binary("weavon", "dist", root=REPO_ROOT),
            cargo_binary("weavon", "release", root=REPO_ROOT),
            cargo_binary("weavon", "debug", root=REPO_ROOT),
        ])
        which_bin = shutil.which("weavon")
        if which_bin:
            bin_candidates.append(Path(which_bin))
    bin_path = next((p for p in bin_candidates if p.is_file()), bin_candidates[0] if bin_candidates else None)

    lib_name = dylib_name()
    lib_candidates: list[Path] = []
    if lib_arg:
        lib_candidates.append(Path(lib_arg))
    elif os.environ.get("WEAVON_LIB_PATH"):
        p = Path(os.environ["WEAVON_LIB_PATH"])
        lib_candidates.append(p / lib_name if p.is_dir() else p)
    else:
        lib_candidates.extend([
            cargo_target_dir(REPO_ROOT) / "dist-lib" / lib_name,
            cargo_target_dir(REPO_ROOT) / "release" / lib_name,
            cargo_target_dir(REPO_ROOT) / "debug" / lib_name,
        ])
    lib_path = next((p for p in lib_candidates if p.is_file()), lib_candidates[0] if lib_candidates else None)

    wasm_candidates: list[Path] = []
    if wasm_arg:
        wasm_candidates.append(Path(wasm_arg))
    elif os.environ.get("WEAVON_WASM_PATH"):
        wasm_candidates.append(Path(os.environ["WEAVON_WASM_PATH"]))
    else:
        wasm_candidates.extend([
            cargo_target_dir(REPO_ROOT) / "wasm32-unknown-unknown" / "dist" / "weavon_wasm.wasm",
            cargo_target_dir(REPO_ROOT) / "wasm32-unknown-unknown" / "release" / "weavon_wasm.wasm",
            REPO_ROOT / "bindings" / "node" / "weavon_wasm.wasm",
        ])
    wasm_path = next((p for p in wasm_candidates if p.is_file()), wasm_candidates[0] if wasm_candidates else None)

    return {"bin": bin_path, "lib": lib_path, "wasm": wasm_path}


def run_cmd(
    cmd: list[str],
    *,
    stdin_text: str | None = None,
    cwd: Path | None = None,
    env: dict[str, str] | None = None,
    timeout: float = 30.0,
) -> subprocess.CompletedProcess[str]:
    merged_env = os.environ.copy()
    if env:
        merged_env.update(env)
    return subprocess.run(
        cmd,
        input=stdin_text,
        cwd=str(cwd) if cwd else None,
        env=merged_env,
        capture_output=True,
        text=True,
        timeout=timeout,
    )


def http_request(
    url: str,
    *,
    method: str = "GET",
    data: bytes | None = None,
    headers: dict[str, str] | None = None,
    timeout: float = 5.0,
) -> tuple[int, dict[str, str], bytes]:
    req = urllib.request.Request(url, data=data, headers=headers or {}, method=method)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            hdrs = {k.lower(): v for k, v in resp.headers.items()}
            return int(resp.status), hdrs, resp.read()
    except urllib.error.HTTPError as err:
        hdrs = {k.lower(): v for k, v in err.headers.items()} if err.headers else {}
        return int(err.code), hdrs, err.read()


def services_dir(work_dir: Path) -> Path:
    return work_dir / "services"


def record_service(work_dir: Path, name: str, record: dict[str, Any]) -> Path:
    path = services_dir(work_dir) / f"{name}.json"
    atomic_write_json(path, record)
    return path


def load_services(work_dir: Path) -> list[tuple[Path, dict[str, Any]]]:
    sdir = services_dir(work_dir)
    if not sdir.is_dir():
        return []
    out: list[tuple[Path, dict[str, Any]]] = []
    for entry in sorted(sdir.glob("*.json")):
        try:
            out.append((entry, json.loads(entry.read_text(encoding="utf-8"))))
        except Exception:
            out.append((entry, {"corrupt": True}))
    return out


class SuiteRecorder:
    def __init__(self, suite: str, work_dir: Path, evidence_dir: Path) -> None:
        self.suite = suite
        self.work_dir = work_dir / suite
        self.evidence_dir = evidence_dir / suite
        self.work_dir.mkdir(parents=True, exist_ok=True)
        self.evidence_dir.mkdir(parents=True, exist_ok=True)
        self.checks: list[dict[str, Any]] = []

    def check(
        self,
        name: str,
        passed: bool,
        detail: str,
        *,
        command: str = "",
        evidence: list[str] | None = None,
    ) -> bool:
        entry = {
            "name": name,
            "passed": bool(passed),
            "detail": detail,
            "command": command,
            "evidence": evidence or [],
        }
        self.checks.append(entry)
        tag = "PASS" if passed else "FAIL"
        print(f"[{tag}] {self.suite}/{name}: {detail}")
        return passed

    def save_text(self, filename: str, content: str) -> str:
        path = self.evidence_dir / filename
        atomic_write_text(path, content)
        return str(path)

    def save_bytes(self, filename: str, content: bytes) -> str:
        path = self.evidence_dir / filename
        path.parent.mkdir(parents=True, exist_ok=True)
        tmp = path.with_suffix(path.suffix + f".tmp.{os.getpid()}")
        tmp.write_bytes(content)
        os.replace(tmp, path)
        return str(path)

    def reset_work_dir(self) -> None:
        shutil.rmtree(self.work_dir)
        self.work_dir.mkdir()

    def finalize(self) -> dict[str, Any]:
        passed_count = sum(1 for c in self.checks if c["passed"])
        failed_count = len(self.checks) - passed_count
        result = {
            "suite": self.suite,
            "passed": failed_count == 0 and len(self.checks) > 0,
            "passed_count": passed_count,
            "failed_count": failed_count,
            "checks": self.checks,
        }
        atomic_write_json(self.evidence_dir / "result.json", result)
        return result


class Rendered(NamedTuple):
    pages: list[Page]
    pngs: list[str]
    failure: str


def render_pages(rec: SuiteRecorder, pdf: Path, name: str) -> Rendered:
    pdftoppm = os.environ.get("PDFTOPPM") or shutil.which("pdftoppm")
    if not pdftoppm:
        return Rendered([], [], "pdftoppm is missing (install poppler)")
    for old in rec.evidence_dir.glob(f"{name}-*.png"):
        old.unlink()
    r = run_cmd([pdftoppm, "-r", str(RENDER_DPI), "-png", str(pdf), str(rec.evidence_dir / name)])
    if r.returncode != 0:
        return Rendered([], [], f"pdftoppm exit {r.returncode}: {r.stderr.strip()}")
    pngs = sorted(str(path) for path in rec.evidence_dir.glob(f"{name}-*.png"))
    return Rendered(render([pdftoppm], pdf, RENDER_DPI), pngs, "")


def wait_for_http_ok(url: str, timeout_s: float = 5.0) -> tuple[int, dict[str, str], bytes]:
    deadline = time.time() + timeout_s
    last_err: Exception | None = None
    while time.time() < deadline:
        try:
            status, hdrs, body = http_request(url, timeout=1.0)
            if status == 200:
                return status, hdrs, body
        except Exception as err:
            last_err = err
        time.sleep(0.05)
    raise RuntimeError(f"Service at {url} did not return HTTP 200 within {timeout_s}s ({last_err})")


def launch_service(
    service: str,
    bin_path: Path,
    work_dir: Path,
    *,
    doc_path: Path | None = None,
    port: int = 0,
    token: str = "weavon-verify-token",
    preview_format: str = "html",
    record_name: str | None = None,
) -> dict[str, Any]:
    if not bin_path.is_file():
        raise RuntimeError(f"Weavon binary not found at {bin_path}")
    reg_name = record_name or service
    existing_path = services_dir(work_dir) / f"{reg_name}.json"
    if existing_path.is_file():
        existing = json.loads(existing_path.read_text(encoding="utf-8"))
        if pid_alive(int(existing.get("pid", 0))):
            raise RuntimeError(
                f"Service '{reg_name}' is already running (pid {existing['pid']}). Run cleanup first."
            )
        existing_path.unlink(missing_ok=True)

    logs_dir = work_dir / "logs"
    logs_dir.mkdir(parents=True, exist_ok=True)
    log_path = logs_dir / f"{reg_name}.log"
    actual_port = port if port > 0 else free_port()

    if service == "server":
        cmd = [str(bin_path), "server", "--host", "127.0.0.1", "--port", str(actual_port)]
        with log_path.open("wb") as log_file:
            proc = subprocess.Popen(cmd, stdout=log_file, stderr=subprocess.STDOUT, start_new_session=True)
        record = {
            "service": service,
            "name": reg_name,
            "pid": proc.pid,
            "port": actual_port,
            "url": f"http://127.0.0.1:{actual_port}",
            "cmd": cmd,
            "log_path": str(log_path),
        }
        record_service(work_dir, reg_name, record)
        try:
            wait_for_http_ok(f"{record['url']}/healthz")
        except Exception:
            stop_pid(proc.pid)
            existing_path.unlink(missing_ok=True)
            raise
        return record

    if service == "mcp-http":
        cmd = [
            str(bin_path),
            "mcp",
            "--http",
            f"127.0.0.1:{actual_port}",
            "--token",
            token,
            "--sandbox",
        ]
        with log_path.open("wb") as log_file:
            proc = subprocess.Popen(cmd, stdout=log_file, stderr=subprocess.STDOUT, start_new_session=True)
        record = {
            "service": service,
            "name": reg_name,
            "pid": proc.pid,
            "port": actual_port,
            "url": f"http://127.0.0.1:{actual_port}/mcp",
            "token": token,
            "cmd": cmd,
            "log_path": str(log_path),
        }
        record_service(work_dir, reg_name, record)
        init_payload = json.dumps({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": {"name": "verify-launch", "version": "1"},
            },
        }).encode("utf-8")
        deadline = time.time() + 5.0
        ready = False
        while time.time() < deadline:
            try:
                status, _, _ = http_request(
                    record["url"],
                    method="POST",
                    data=init_payload,
                    headers={
                        "Content-Type": "application/json",
                        "Authorization": f"Bearer {token}",
                        "Accept": "application/json, text/event-stream",
                    },
                    timeout=1.0,
                )
                if status == 200:
                    ready = True
                    break
            except Exception:
                pass
            time.sleep(0.05)
        if not ready:
            stop_pid(proc.pid)
            existing_path.unlink(missing_ok=True)
            raise RuntimeError(f"MCP HTTP server at {record['url']} did not answer initialize")
        return record

    if service == "preview":
        if doc_path is None:
            doc_path = work_dir / "preview-seed.md"
            doc_path.write_text("# Preview Seed\n\nInitial paragraph.\n", encoding="utf-8")
        cmd = [
            str(bin_path),
            "preview",
            str(doc_path),
            "--format",
            preview_format,
            "--port",
            str(port),
        ]
        with log_path.open("wb") as log_file:
            proc = subprocess.Popen(cmd, stdout=log_file, stderr=subprocess.STDOUT, start_new_session=True)
        record = {
            "service": service,
            "name": reg_name,
            "pid": proc.pid,
            "port": port,
            "url": "",
            "doc_path": str(doc_path),
            "format": preview_format,
            "cmd": cmd,
            "log_path": str(log_path),
        }
        record_service(work_dir, reg_name, record)
        deadline = time.time() + 5.0
        url = ""
        while time.time() < deadline:
            if log_path.is_file():
                text = log_path.read_text(encoding="utf-8", errors="replace")
                match = re.search(r"http://127\.0\.0\.1:(\d+)", text)
                if match:
                    url = match.group(0)
                    record["url"] = url
                    record["port"] = int(match.group(1))
                    record_service(work_dir, reg_name, record)
                    break
            time.sleep(0.05)
        if not url:
            stop_pid(proc.pid)
            existing_path.unlink(missing_ok=True)
            raise RuntimeError(f"Preview server did not print a loopback URL. Log: {log_path}")
        probe = "/document.pdf" if preview_format == "pdf" else "/content"
        try:
            wait_for_http_ok(f"{url}{probe}")
        except Exception:
            stop_pid(proc.pid)
            existing_path.unlink(missing_ok=True)
            raise
        return record

    raise RuntimeError(f"Unknown service '{service}'")


def stop_service_record(work_dir: Path, name: str) -> str:
    path = services_dir(work_dir) / f"{name}.json"
    if not path.is_file():
        return "not-found"
    data = json.loads(path.read_text(encoding="utf-8"))
    pid = int(data.get("pid", 0))
    outcome = stop_pid(pid)
    path.unlink(missing_ok=True)
    return outcome
