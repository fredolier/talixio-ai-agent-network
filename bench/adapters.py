"""How each harness is given a task and read afterwards. An adapter returns what the agent said
(`state`: achieved, impossible or timeout; `text`), and what it cost (`usd`, `tokens`, `calls`)."""
import hashlib
import http.client
import json
import os
import secrets
import shutil
import socket
import ssl
import subprocess
import sys
import time
from pathlib import Path

POLL_SECONDS = 0.5
START_SECONDS = 30
MINUTES = 20


class Broken(Exception):
    """The run could not take place: says nothing of the agent."""

    def __init__(self, reason, usd=0.0):
        super().__init__(reason)
        self.usd = usd


def order(brief, work):
    return f"{brief['objective'].strip()}\n\nWork directory: {work}. Python 3: {sys.executable}."


def cost(candidate, line):
    """Dollars, from the prices written in the candidates' file (per million tokens)."""
    fresh = line["input"] + line["cache_write"]
    return (fresh * candidate["price_in"] + line["cache_read"] * candidate.get("price_cached", candidate["price_in"]) + line["output"] * candidate["price_out"]) / 1e6


class Master:
    """A master of the fleet of its own, for one run: nothing is shared with another."""

    def __init__(self, candidate, work, tmp, tokens):
        self.token = secrets.token_hex(24)
        self.port = free_port()
        self.state = tmp / "state"
        quote = json.dumps
        key = f"api_key_env = {quote(candidate['key_env'])}\n" if candidate.get("key_env") else ""
        harness = "\n".join(f"{name} = {quote(value)}" for name, value in candidate.get("harness", {}).items())
        config = tmp / "talixio.toml"
        config.write_text(f"""model = "main"
listen = "127.0.0.1:{self.port}"
state_dir = {quote(str(self.state))}
[harness]
{harness}
[models.main]
provider = {quote(candidate.get('provider', 'openai'))}
base_url = {quote(candidate['base_url'])}
model = {quote(candidate['model'])}
{key}
[capabilities]
fs_read = [{quote(str(work))}]
fs_write = [{quote(str(work))}]
max_tokens = {tokens}
[[capabilities.exec]]
program = {quote(os.path.realpath(sys.executable))}
args = ["{{read}}"]
cwd = {quote(str(work))}
""", encoding="utf-8")
        program = candidate.get("program") or shutil.which("talixio-agent")
        if not program:
            raise Broken("no talixio-agent: give `program` in the candidates' file")
        self.log = (tmp / "master.log").open("wb")
        self.process = subprocess.Popen([program, "root", "--config", str(config)], env={**os.environ, "TALIXIO_API_TOKEN": self.token}, stdin=subprocess.DEVNULL, stdout=self.log, stderr=self.log)

    def __enter__(self):
        end = time.monotonic() + START_SECONDS
        while time.monotonic() < end and self.process.poll() is None:
            try:
                self.call("GET", "/api/health")
                return self
            except (OSError, http.client.HTTPException, ValueError):
                time.sleep(0.1)
        said = (Path(self.log.name)).read_text(errors="replace")[-400:]
        self.__exit__()
        raise Broken(f"the master did not start: {said}")

    def __exit__(self, *_):
        self.process.terminate()
        try:
            self.process.wait(10)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()
        self.log.close()

    def call(self, method, path, body=None):
        """One request, over TLS, to the certificate this master wrote, and no other."""
        context = ssl.create_default_context()
        context.check_hostname, context.verify_mode = False, ssl.CERT_NONE
        link = http.client.HTTPSConnection("127.0.0.1", self.port, context=context, timeout=30)
        try:
            link.connect()
            seen = hashlib.sha256(link.sock.getpeercert(binary_form=True)).hexdigest()
            if seen != (self.state / "tls-fingerprint").read_text().strip().replace(":", "").lower():
                raise Broken("another program answers on the master's port")
            link.request(method, path, json.dumps(body) if body else None, {"Authorization": f"Bearer {self.token}", "Content-Type": "application/json"})
            reply = link.getresponse()
            return json.loads(reply.read() or b"null")
        finally:
            link.close()


def free_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def fleet(candidate, brief, work, tmp, limit_usd):
    # the budget in tokens that the money left buys, at the dearest price: a hard limit in the master
    tokens = int(min(candidate.get("max_tokens", 3_000_000), limit_usd / max(candidate["price_in"], candidate["price_out"], 1e-9) * 1e6))
    with Master(candidate, work, tmp, tokens) as master:
        given = master.call("POST", "/api/missions", {"objective": order(brief, work), "criterion": brief["criterion"]})
        if "id" not in given:
            raise Broken(f"mission refused: {given}")
        end = time.monotonic() + candidate.get("minutes", MINUTES) * 60
        error = None
        while True:
            # the mission is read last: concluded meanwhile, it must not pass for one the agent left there
            idle = master.call("GET", "/api/tree").get("status") == "idle"
            events = master.call("GET", "/api/activity?after=0&limit=5000")["events"]
            mission = master.call("GET", f"/api/missions/{given['id']}")
            # a turn that ended on an error waits for the person: nobody will come
            error = next((e["text"] for e in reversed(events) if e["kind"] == "error"), None)
            if mission["state"] != "running" or time.monotonic() > end or error:
                break
            if idle and any(e["kind"] == "message" for e in events):
                break
            time.sleep(POLL_SECONDS)
        # what happened up to the end, the last reading above being older than the conclusion
        events = master.call("GET", "/api/activity?after=0&limit=5000")["events"]
        line = master.call("GET", "/api/spend?days=2")["total"]
    usd = cost(candidate, line)
    if error and mission["state"] == "running" and "budget" not in error:
        raise Broken(error, usd)
    said = [e["text"] for e in events if e["kind"] == "message"]
    state = mission["state"] if mission["state"] != "running" else "timeout" if time.monotonic() > end else "stopped"
    return {
        "state": state,
        "text": "\n".join([mission.get("result") or "", *said[-1:]]),
        "usd": usd,
        "tokens": sum(line[k] for k in ("input", "output", "cache_read", "cache_write")),
        "calls": line["calls"],
        "tool_errors": sum(e["kind"] == "tool_error" for e in events),
        "harness": [e["text"] for e in events if e["kind"] == "harness"],
    }


def claude(candidate, brief, work, tmp, limit_usd):
    """Claude Code, alone with the task: no setting, connector or memory of the person's. `env` points
    it at another provider that speaks Anthropic's API; `key_env` names the variable that holds its key."""
    program = candidate.get("program") or shutil.which("claude")
    if not program:
        raise Broken("no claude command")
    env = {**os.environ, **candidate.get("env", {})}
    if candidate.get("key_env"):
        env["ANTHROPIC_AUTH_TOKEN"] = os.environ.get(candidate["key_env"], "")
    python = os.path.realpath(sys.executable)
    end = "If it cannot be done as things stand, say so and start your last message with IMPOSSIBLE."
    command = [
        program, "-p", f"{order(brief, work)}\n\nDone when: {brief['criterion']}\n{end}",
        "--output-format", "json", "--model", candidate["model"], "--setting-sources", "", "--strict-mcp-config", "--no-session-persistence",
        "--permission-mode", "acceptEdits", "--allowedTools", f"Read,Write,Edit,Glob,Grep,Bash({python}:*)", "--disallowedTools", "WebFetch,WebSearch",
        "--max-budget-usd", f"{max(limit_usd, 0.01):.2f}",
    ]
    try:
        run = subprocess.run(command, cwd=work, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=candidate.get("minutes", MINUTES) * 60)
    except subprocess.TimeoutExpired:
        # what it spent is unknown: counted as all it was allowed, so that the limit holds
        return {"state": "timeout", "text": "", "usd": limit_usd, "tokens": 0, "calls": 0}
    try:
        reply = json.loads(run.stdout)
    except ValueError:
        raise Broken(f"claude: {(run.stderr or run.stdout)[-300:]}") from None
    usage = reply.get("usage", {})
    line = {"input": usage.get("input_tokens", 0), "output": usage.get("output_tokens", 0), "cache_read": usage.get("cache_read_input_tokens", 0), "cache_write": usage.get("cache_creation_input_tokens", 0)}
    # Claude Code prices every model as one of Anthropic's: another provider's prices are the file's
    usd = cost(candidate, line) if "price_in" in candidate else reply.get("total_cost_usd", 0.0)
    if reply.get("is_error") and reply.get("subtype") in (None, "success"):
        raise Broken(f"claude: {reply.get('result')}", usd)
    text = reply.get("result") or ""
    state = "impossible" if text.lstrip("*# ").startswith("IMPOSSIBLE") else "stopped" if reply.get("is_error") else "achieved"
    return {"state": state, "text": text, "usd": usd, "tokens": sum(line.values()), "calls": reply.get("num_turns", 0)}


ADAPTERS = {"fleet": fleet, "claude": claude}
