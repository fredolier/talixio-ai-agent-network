#!/usr/bin/env python3
"""GitHub's releases API reduced to one release, for the rehearsal: github.py <version> <folder of the .deb> <port>."""
import hashlib, http.server, json, os, sys

version, folder, port = sys.argv[1], sys.argv[2], int(sys.argv[3])
files = {n: open(os.path.join(folder, n), "rb").read() for n in os.listdir(folder) if n.endswith(".deb")}
files["SHA256SUMS"] = "".join(f"{hashlib.sha256(d).hexdigest()}  {n}\n" for n, d in files.items()).encode()


class Releases(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        repo, _, what = self.path.partition("/releases/")
        if what.startswith("assets/"):
            body = files[what.removeprefix("assets/")]
        else:
            assets = [{"name": n, "url": f"http://127.0.0.1:{port}{repo}/releases/assets/{n}"} for n in files]
            body = json.dumps({"tag_name": f"v{version}", "assets": assets}).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


http.server.ThreadingHTTPServer(("127.0.0.1", port), Releases).serve_forever()
