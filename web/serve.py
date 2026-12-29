"""Serve a staged editor on loopback with the private page and worker policy."""

import argparse
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

from stage import CSP, OFFLINE_CSP, SERVER_CSP


def policy_for(path):
    if path == "/server.html":
        return SERVER_CSP
    if path == "/offline.js":
        return OFFLINE_CSP
    return CSP


class EditorHandler(SimpleHTTPRequestHandler):
    def end_headers(self):
        path = urlsplit(self.path).path
        if path == "/offline.js":
            self.send_header("Cache-Control", "public, max-age=3600")
        self.send_header("Content-Security-Policy", policy_for(path))
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Referrer-Policy", "no-referrer")
        super().end_headers()

    def list_directory(self, path):
        self.send_error(404)


def server(directory, port):
    handler = partial(EditorHandler, directory=str(directory))
    return ThreadingHTTPServer(("127.0.0.1", port), handler)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--port", default=3030, type=int)
    args = parser.parse_args()
    if not (args.directory / "weavon.local.js").is_file():
        parser.error("Run stage.py first and give the staged directory.")
    with server(args.directory, args.port) as http:
        print(f"http://127.0.0.1:{http.server_port}/", flush=True)
        http.serve_forever()
