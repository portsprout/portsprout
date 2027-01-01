#!/usr/bin/env python3
"""Serves a built page on this computer with its _headers: serve.py FOLDER [PORT]"""
import functools
import http.server
import pathlib
import sys


def headers(site):
    lines = (site / "_headers").read_text().splitlines()[1:]
    return [line.strip().split(": ", 1) for line in lines if line.strip()]


class Handler(http.server.SimpleHTTPRequestHandler):
    extra = []

    def end_headers(self):
        for name, value in self.extra:
            self.send_header(name, value)
        super().end_headers()

    def log_message(self, *_):
        pass


def server(site, port=0):
    site = pathlib.Path(site)
    handler = type("Site", (Handler,), {"extra": headers(site)})
    return http.server.ThreadingHTTPServer(
        ("127.0.0.1", port), functools.partial(handler, directory=str(site)))


if __name__ == "__main__":
    if len(sys.argv) not in (2, 3):
        sys.exit(__doc__)
    with server(sys.argv[1], int(sys.argv[2]) if len(sys.argv) == 3 else 8080) as running:
        print(f"http://localhost:{running.server_address[1]}")
        try:
            running.serve_forever()
        except KeyboardInterrupt:
            pass
