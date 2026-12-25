"""A scripted model server for the tests of the bench: it solves `infra-cause` the way a clumsy
open-weight model would. Its calls are written in the text or with a trailing comma, it asks for a
tool that does not exist, and it first concludes on a file it has not written."""
import json
import re
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

CAUSE = '{"machine": "db", "service": "postgres", "first_sign": "02:20:41", "cause": "disk_full", "evidence": "02:20:41 postgres: could not extend file \\"base/16384/24601\\": No space left on device"}'


def native(name, arguments):
    return {"role": "assistant", "content": None, "tool_calls": [{"id": "call00001", "type": "function", "function": {"name": name, "arguments": arguments}}]}


def written(name, arguments):
    return {"role": "assistant", "content": f"<tool_call>{json.dumps({'name': name, 'arguments': arguments})}</tool_call>"}


def answer(messages):
    """The next step, from what the conversation already holds."""
    said = json.dumps(messages, ensure_ascii=False)
    work = re.search(r"Work directory: (\S+)\. Python", messages[1]["content"])[1]
    mission = re.search(r'mission=\\"(m-[^\\"]+)\\"', said)[1]
    done = {"id": mission, "outcome": "achieved", "summary": "The database's disk was full.", "evidence": f"{work}/cause.json"}
    steps = [
        native("read", json.dumps({"path": f"{work}/logs/db.log"})),
        written("read_file", {"path": f"{work}/logs/db.log"}),
        native("finish_api_mission", json.dumps(done)),
        native("write_file", json.dumps({"path": f"{work}/cause.json", "content": CAUSE})[:-1] + ",}"),
        native("finish_api_mission", json.dumps(done)),
    ]
    if messages[-1]["role"] == "tool" and "finish_api_mission" in json.dumps(messages[-2]) and "not concluded" not in messages[-1]["content"]:
        return {"role": "assistant", "content": "Done."}
    taken = sum(message["role"] == "assistant" for message in messages)
    return steps[taken] if taken < len(steps) else {"role": "assistant", "content": "Done."}


class Handler(BaseHTTPRequestHandler):
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        reply = json.dumps({"choices": [{"message": answer(body["messages"])}], "usage": {"prompt_tokens": 1000, "completion_tokens": 100}}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(reply)))
        self.end_headers()
        self.wfile.write(reply)

    def log_message(self, *_):
        pass


def start():
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server
