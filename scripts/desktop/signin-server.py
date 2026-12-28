#!/usr/bin/env python3
"""As much of a Zack server as the first step of a sign-in needs. It writes every page a browser asks for
into a file, to the letter. For prove-windows.ps1.

  scripts/desktop/signin-server.py <port> <file> <path of the sign-in page>
"""
import http.server
import json
import sys

port, file, page = int(sys.argv[1]), sys.argv[2], sys.argv[3]


class Server(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        with open(file, "a", encoding="utf-8") as log:
            log.write(self.path + "\n")
        self.answer(200, "text/html", b"<title>Sign-in</title><h1>The page is here</h1>")

    def do_POST(self):
        self.rfile.read(int(self.headers.get("Content-Length", 0)))
        if self.path == "/oauth/device/code":
            code = {"device_code": "proof", "user_code": "AB-CD", "interval": 5, "expires_in": 600,
                    "verification_uri_complete": f"http://127.0.0.1:{port}{page}"}
            self.answer(200, "application/json", json.dumps(code).encode())
        else:
            self.answer(400, "application/json", b'{"error": "authorization_pending"}')

    def answer(self, status, kind, body):
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


http.server.ThreadingHTTPServer(("127.0.0.1", port), Server).serve_forever()
