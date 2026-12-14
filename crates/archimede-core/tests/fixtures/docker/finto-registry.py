# Finto registry per le fixture di push (genera.sh): la modalità dipende dal primo
# componente del nome del repository (denied/, ratelimit/, fivexx/, noauth/, odd/).
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ERRORS = {
    "denied": (403, {}, "DENIED", "requested access to the resource is denied"),
    "ratelimit": (429, {"Retry-After": "7"}, "TOOMANYREQUESTS", "retry-after: 7s, allowed: 44000/minute"),
    "fivexx": (503, {}, None, None),
    "noauth": (401, {"WWW-Authenticate": 'Basic realm="fake"'}, "UNAUTHORIZED", "authentication required"),
    "odd": (400, {}, "UNSUPPORTED", "The operation is unsupported."),
}

class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def reply(self, code, headers=None, body=b""):
        self.send_response(code)
        self.send_header("Docker-Distribution-API-Version", "registry/2.0")
        for k, v in (headers or {}).items():
            self.send_header(k, v)
        self.send_header("Content-Length", str(len(body)))
        if body:
            self.send_header("Content-Type", "application/json")
        self.end_headers()
        if body and self.command != "HEAD":
            self.wfile.write(body)
    def handle_any(self):
        n = int(self.headers.get("Content-Length") or 0)
        if n:
            self.rfile.read(n)
        if self.path in ("/v2/", "/v2"):
            return self.reply(200, {}, b"{}")
        mode = self.path.split("/")[2] if self.path.startswith("/v2/") else ""
        if mode in ERRORS and self.command in ("POST", "PUT", "PATCH"):
            code, headers, ecode, msg = ERRORS[mode]
            if ecode is None:
                return self.reply(code, headers, b"<html><body>Service Unavailable</body></html>")
            body = json.dumps({"errors": [{"code": ecode, "message": msg, "detail": None}]}).encode()
            return self.reply(code, headers, body)
        if self.command == "HEAD":
            return self.reply(404)
        return self.reply(404, {}, json.dumps({"errors": [{"code": "BLOB_UNKNOWN", "message": "blob unknown"}]}).encode())
    do_GET = do_HEAD = do_POST = do_PUT = do_PATCH = handle_any

ThreadingHTTPServer(("0.0.0.0", 5000), H).serve_forever()
