"""What the checks clone from: git's own server, over https, on 8443.

Every repository of `/srv/git` is served. One beneath `/private/` only to
`me` with the password `hunter2`. `/moved/…` is what has moved to `/…`.
"""

import base64
import http.server
import os
import ssl
import subprocess
import sys
import time

AUTHORIZED = "Basic " + base64.b64encode(b"me:hunter2").decode()


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def chunks(self):
        """A body in parts, as git sends a long one."""
        whole = b""
        while size := int(self.rfile.readline(), 16):
            whole += self.rfile.read(size)
            self.rfile.readline()
        self.rfile.readline()
        return whole

    def answered(self):
        path, _, query = self.path.partition("?")
        chunked = self.headers.get("transfer-encoding") == "chunked"
        body = self.chunks() if chunked else self.rfile.read(int(self.headers.get("content-length") or 0))
        if path.startswith("/moved/"):
            self.send_response(301)
            self.send_header("location", self.path.removeprefix("/moved"))
            self.send_header("content-length", "0")
            self.end_headers()
            return
        if path.startswith("/slow/"):
            time.sleep(60)
        if path.startswith("/private/") and self.headers.get("authorization") != AUTHORIZED:
            self.send_response(401)
            self.send_header("www-authenticate", "Basic realm=x")
            self.send_header("content-length", "0")
            self.end_headers()
            return
        environment = {"PATH": os.environ["PATH"], "GIT_PROJECT_ROOT": "/srv/git", "GIT_HTTP_EXPORT_ALL": "1", "PATH_INFO": path, "QUERY_STRING": query, "REQUEST_METHOD": self.command, "CONTENT_TYPE": self.headers.get("content-type", ""), "HTTP_CONTENT_ENCODING": self.headers.get("content-encoding", ""), "GIT_PROTOCOL": self.headers.get("git-protocol", ""), "REMOTE_ADDR": "127.0.0.1", "GIT_CONFIG_COUNT": "2", "GIT_CONFIG_KEY_0": "safe.directory", "GIT_CONFIG_VALUE_0": "*", "GIT_CONFIG_KEY_1": "uploadpack.allowAnySHA1InWant", "GIT_CONFIG_VALUE_1": "false"}
        said = subprocess.run(["git", "http-backend"], input=body, env=environment, stdout=subprocess.PIPE).stdout
        head, _, body = said.partition(b"\r\n\r\n")
        lines = [line.decode().split(": ", 1) for line in head.split(b"\r\n")]
        status = next((value for name, value in lines if name == "Status"), "200")
        self.send_response(int(status.split()[0]))
        for name, value in lines:
            if name.lower() not in ("status", "content-length"):
                self.send_header(name, value)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    do_GET = do_POST = answered


server = http.server.ThreadingHTTPServer(("127.0.0.1", 8443), Handler)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(sys.argv[1], sys.argv[2])
server.socket = context.wrap_socket(server.socket, server_side=True, do_handshake_on_connect=False)
server.serve_forever()
