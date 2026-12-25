#!/usr/bin/env python3
"""Stand-ins for the rehearsal of the weekend's installation (rehearse.sh), run on the CI machine:
- a model server (OpenAI-compatible, plain http on 127.0.0.1) that plays the master and the code/lead role, by
  reading the tools it is offered: it never invents a path or a permission the master did not give;
- a forge (https, its own CA) that serves a git repository over smart HTTP (git http-backend, a token required)
  and answers GitLab's merge-request API, as gitlab.com would for a session that opens a draft MR.
Everything it sees is written to <dir>/events.jsonl for the checks. Test code: never installed anywhere."""
import base64, json, os, re, ssl, subprocess, sys, threading, time, urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

DIR = sys.argv[1]
MODEL_PORT, FORGE_PORT = int(sys.argv[2]), int(sys.argv[3])
WORK = sys.argv[4]                         # the folder the master may write in, given to code/lead for its briefs
GIT_TOKEN = "e2e-git-token-0123456789"
PROJECT = "acme/e2e"
lock = threading.Lock()


def event(kind, **data):
    with lock, open(f"{DIR}/events.jsonl", "a") as f:
        f.write(json.dumps(dict(kind=kind, at=time.time(), **data)) + "\n")


# ---------------------------------------------------------------- the model
def tool_names(body):
    return {t["function"]["name"]: t["function"].get("description", "") for t in body.get("tools") or []}


def program(tools, name):
    m = re.search(r"(/[^\s;<>]*?/" + re.escape(name) + r")\b", tools.get("run_command", ""))
    return m.group(1) if m else None


def call(name, args):
    return {"role": "assistant", "content": None, "tool_calls": [{"id": f"c{int(time.time()*1000)}", "type": "function", "function": {"name": name, "arguments": json.dumps(args)}}]}


def say(text):
    return {"role": "assistant", "content": text}


def text_of(m):
    c = m.get("content")
    if isinstance(c, list):
        return " ".join(p.get("text", "") for p in c if isinstance(p, dict))
    return c or ""


def last_call(messages):
    for m in reversed(messages):
        if m.get("role") == "assistant" and m.get("tool_calls"):
            f = m["tool_calls"][0]["function"]
            return f["name"], json.loads(f.get("arguments") or "{}")
    return None, {}


def lead(body, tools):
    msgs = body["messages"]
    last = msgs[-1]
    name, args = last_call(msgs)
    out = text_of(last)
    brief = f"{WORK}/brief-e2e.md"
    if last["role"] != "tool":
        if name is None:
            return call("write_file", {"path": brief, "content": "# Add a HELLO file\n\nCreate HELLO.md at the root with one line: hello from the rehearsal.\nAcceptance: HELLO.md exists.\n"})
        return say("Waiting.")
    if name == "write_file":
        start = program(tools, "code-start")
        if not start:
            event("model.error", why="no code-start among the lead's commands", tools=tools.get("run_command", "")[:2000])
            return call("finish_mission", {"outcome": "impossible", "summary": "code-start is not among my commands", "evidence": "tool list"})
        return call("run_command", {"program": start, "args": ["e2e", "hello", brief]})
    if name == "run_command" and args.get("program", "").endswith("/code-start"):
        m = re.search(r"\b(cs-[0-9a-f]{12})\b", out)
        if not m:
            event("lead.start_failed", output=out[:3000])
            return call("finish_mission", {"outcome": "impossible", "summary": "code-start failed: " + out[:500], "evidence": out[:1000]})
        return call("run_command", {"program": program(tools, "code-status"), "args": [m.group(1)]})
    if name == "run_command" and args.get("program", "").endswith("/code-status"):
        sid = args["args"][0]
        if re.search(rf"session {sid}: (running|created)", out):
            time.sleep(5)       # a session lasts a while: the lead looks again later, not in a tight loop
            return call("run_command", {"program": program(tools, "code-status"), "args": [sid]})
        return call("run_command", {"program": program(tools, "code-result"), "args": [sid]})
    if name == "run_command" and args.get("program", "").endswith("/code-result"):
        event("lead.result", output=out[:6000])
        return call("finish_mission", {"outcome": "achieved" if "pull request: https://" in out else "impossible",
                                       "summary": "Session on e2e:\n" + out[:3000], "evidence": out[:1000]})
    return say("Nothing more to do.")


def master(body, tools):
    msgs = body["messages"]
    every = "\n".join(text_of(m) for m in msgs if m.get("role") in ("user", "tool"))
    mid = re.findall(r'mission="(m-[0-9a-f]+)"', every)
    mid = mid[-1] if mid else ""
    last = msgs[-1]
    out = text_of(last)
    name, _ = last_call(msgs)
    if last["role"] == "tool" and name == "run_command":
        event("master.code_image", output=out[:3000])
        return call("finish_api_mission", {"id": mid, "outcome": "achieved" if "error" not in out.lower()[:200] else "impossible", "summary": out[:2000], "evidence": out[:500]})
    if last["role"] == "tool" and name == "spawn_agent":
        event("master.spawned", output=out[:1000])
        return say("The lead works on it.")
    if last["role"] == "tool" and name == "finish_api_mission":
        return say("Done.")
    if last["role"] == "user" and "Build the code sessions' image" in out:
        image = program(tools, "code-image")
        if not image:
            event("model.error", why="no code-image among the master's commands", tools=tools.get("run_command", "")[:2000])
            return call("finish_api_mission", {"id": mid, "outcome": "impossible", "summary": "code-image is not among my commands", "evidence": "tool list"})
        return call("run_command", {"program": image, "args": []})
    if last["role"] == "user" and "Development objective" in out and name != "spawn_agent":
        return call("spawn_agent", {"name": "lead-e2e", "role": "code/lead", "instructions": "Work as your role says.",
                                    "objective": "Development objective on the project e2e: add a HELLO.md file at the root. One session.",
                                    "success_criteria": "A session pushed a branch with HELLO.md and its draft merge request is open.",
                                    "capabilities": {"fs_read": [WORK], "fs_write": [WORK]}})
    if last["role"] == "user" and "lead-e2e" in out and mid:
        event("master.report", text=out[:4000])
        return call("finish_api_mission", {"id": mid, "outcome": "achieved" if "pull request: https://" in out else "impossible", "summary": out[:3000], "evidence": out[:1000]})
    return say("Noted.")


class Model(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0))) or b"{}")
        tools = tool_names(body)
        # the master has finish_api_mission (and every pack command); the lead has code-start but no API missions
        who = "master" if "finish_api_mission" in tools else "lead" if "code-start" in tools.get("run_command", "") else "other"
        try:
            message = lead(body, tools) if who == "lead" else master(body, tools) if who == "master" else say("Nothing for me.")
        except Exception as e:      # the rehearsal says what broke rather than hanging
            event("model.exception", who=who, error=repr(e))
            message = say("error in the stand-in model: " + repr(e))
        event("model", who=who, last=text_of(body["messages"][-1])[:600], answer=message)
        data = json.dumps({"id": "x", "object": "chat.completion", "model": "stand-in", "choices": [{"index": 0, "message": message, "finish_reason": "tool_calls" if message.get("tool_calls") else "stop"}],
                           "usage": {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


# ---------------------------------------------------------------- the forge
class Forge(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *a):
        pass

    def reply(self, code, obj, headers=()):
        data = json.dumps(obj).encode()
        self.send_response(code)
        for k, v in headers:
            self.send_header(k, v)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def body(self):
        if self.headers.get("Transfer-Encoding", "").lower() == "chunked":
            out = b""
            while True:
                size = int(self.rfile.readline().strip().split(b";")[0], 16)
                if size == 0:
                    self.rfile.readline()
                    return out
                out += self.rfile.read(size)
                self.rfile.readline()
        return self.rfile.read(int(self.headers.get("Content-Length", 0) or 0))

    def handle_any(self):
        path, _, query = self.path.partition("?")
        data = self.body()
        if path.startswith("/api/v4/"):
            return self.api(path, query, data)
        if not path.startswith(f"/{PROJECT}/"):
            return self.reply(404, {"message": "404 Not found"})
        want = "Basic " + base64.b64encode(f"x-access-token:{GIT_TOKEN}".encode()).decode()
        if self.headers.get("Authorization") != want:
            event("forge.git_unauthenticated", path=path)
            return self.reply(401, {"message": "401 Unauthorized"}, [("WWW-Authenticate", 'Basic realm="forge"')])
        env = dict(os.environ, GIT_PROJECT_ROOT=f"{DIR}/git", GIT_HTTP_EXPORT_ALL="1", PATH_INFO=path, QUERY_STRING=query, REQUEST_METHOD=self.command,
                   CONTENT_TYPE=self.headers.get("Content-Type", ""), CONTENT_LENGTH=str(len(data)), REMOTE_USER="x-access-token", REMOTE_ADDR=self.client_address[0])
        if self.headers.get("Content-Encoding"):
            env["HTTP_CONTENT_ENCODING"] = self.headers["Content-Encoding"]
        if self.headers.get("Git-Protocol"):
            env["GIT_PROTOCOL"] = self.headers["Git-Protocol"]
        p = subprocess.run(["git", "http-backend"], input=data, capture_output=True, env=env)
        head, _, rest = p.stdout.partition(b"\r\n\r\n")
        if not rest and b"\n\n" in p.stdout:
            head, _, rest = p.stdout.partition(b"\n\n")
        status, headers = 200, []
        for line in head.decode("latin-1").splitlines():
            k, _, v = line.partition(":")
            if k.lower() == "status":
                status = int(v.strip().split()[0])
            elif k:
                headers.append((k, v.strip()))
        if "git-receive-pack" in path and self.command == "POST":
            event("forge.push", path=path, status=status)
        self.send_response(status)
        for k, v in headers:
            self.send_header(k, v)
        self.send_header("Content-Length", str(len(rest)))
        self.end_headers()
        self.wfile.write(rest)

    def api(self, path, query, data):
        if self.headers.get("Authorization") != f"Bearer {GIT_TOKEN}":
            event("forge.api_unauthenticated", path=path)
            return self.reply(401, {"message": "401 Unauthorized"})
        repo = "/api/v4/projects/" + urllib.parse.quote(PROJECT, safe="")
        if path == "/api/v4/projects" and self.command == "GET":
            return self.reply(200, [{"id": 7, "path_with_namespace": PROJECT, "last_activity_at": "2026-12-25T10:00:00Z"}])
        if path == repo and self.command == "GET":
            return self.reply(200, {"id": 7, "path_with_namespace": PROJECT, "default_branch": "main"})
        if path == repo + "/repository/branches/main" and self.command == "GET":
            return self.reply(200, {"name": "main", "protected": True, "can_push": False})
        if path == repo + "/merge_requests" and self.command == "GET":
            return self.reply(200, [])
        if path == repo + "/merge_requests" and self.command == "POST":
            mr = json.loads(data or b"{}")
            event("forge.merge_request", request=mr)
            return self.reply(201, {"iid": 1, "web_url": f"https://forge.invalid/{PROJECT}/-/merge_requests/1", "title": mr.get("title"), "draft": str(mr.get("title", "")).startswith("Draft:")})
        event("forge.api_unknown", path=path, method=self.command)
        return self.reply(404, {"message": "404 Not found"})

    do_GET = do_POST = handle_any


model = ThreadingHTTPServer(("127.0.0.1", MODEL_PORT), Model)
forge = ThreadingHTTPServer(("0.0.0.0", FORGE_PORT), Forge)
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.load_cert_chain(f"{DIR}/forge.crt", f"{DIR}/forge.key")
forge.socket = ctx.wrap_socket(forge.socket, server_side=True)
threading.Thread(target=forge.serve_forever, daemon=True).start()
event("fakes.ready", model=MODEL_PORT, forge=FORGE_PORT)
model.serve_forever()
