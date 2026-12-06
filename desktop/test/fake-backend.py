"""Stands in for the real backend in tests: serves one page and prints the line the desktop app waits for."""
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer

mode = sys.argv[sys.argv.index("--mode") + 1] if "--mode" in sys.argv else "ok"
port = int(sys.argv[sys.argv.index("--port") + 1])
if mode == "crash":
    print("config.json is missing.", file=sys.stderr)
    sys.exit(2)

PAGE = (b"<!doctype html><title>Fake backend</title><h1>Fake backend page</h1>"
        b"<a href='https://example.org/' target='_blank'>external</a>")


class Page(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(PAGE)

    def log_message(self, *_):
        pass


server = HTTPServer(("127.0.0.1", port), Page)
if mode == "ok":
    print(f"Live page: http://127.0.0.1:{port}  (press Ctrl+C here to quit)", flush=True)
try:
    server.serve_forever()
except KeyboardInterrupt:
    pass
