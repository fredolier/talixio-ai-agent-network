"""Shared by the park pack's commands: the talixio-cli API of the admin machine, for one park, and ssh to that park's
machines, with what the operator gave to these commands alone.

The API listens on the admin machine's own loopback. It is reached through one ssh connection that carries nothing else
(`ssh -W`, like a pipe): no port is opened on this machine, where another program could use it. A machine's address,
account and host key come from that API, never from the agent, and ssh accepts that host key only."""
import atexit, base64, http.client, ipaddress, json, os, re, shutil, socket, subprocess, sys, tempfile

API_PORT = 8081  # talixio-cli's own service (talixio-cli-api)
MACHINE = re.compile(r"[a-z][a-z0-9]{1,15}-[a-z0-9]{5}")
WHERE = re.compile(r"([a-z_][a-z0-9_-]{0,31})@([A-Za-z0-9][A-Za-z0-9.-]{0,252})(?::([0-9]{1,5}))?")
HOSTKEY = re.compile(r"(?:ssh-ed25519|ssh-rsa|ecdsa-sha2-nistp(?:256|384|521)) [A-Za-z0-9+/=]{40,1000}")
OPERATOR = "this is for the operator, not for you"


def stop(name, why):
    sys.exit(f"{name}: {why}")


def plain(text, limit=60000):
    """What came from outside, printable and bounded; a long output keeps its end."""
    text = text if isinstance(text, str) else text.decode("utf-8", "replace")
    cleaned = "".join(c if (c.isprintable() or c in "\n\t") else " " for c in text)
    return cleaned if len(cleaned) <= limit else f"[... the first {len(cleaned) - limit} characters are cut]\n" + cleaned[-limit:]


def whole(name, value, what, most):
    if not re.fullmatch(r"[0-9]{1,5}", value) or not 1 <= int(value) <= most:
        stop(name, f"{what} is a whole number from 1 to {most}")
    return int(value)


def machine_name(name, value):
    if not MACHINE.fullmatch(value):
        stop(name, "a machine is named as park-status and park-create print it (flotte-ab2cd)")
    return value


class Park:
    def __init__(self, name):
        self.name = name
        key, token = os.environ.get("PARK_SSH_KEY", ""), os.environ.get("PARK_TOKEN", "")
        self.api, self.api_key = self._where("PARK_API")
        if not key or not token or not self.api:
            stop(name, "no park was given to this command (the operator adds PARK_SSH_KEY, PARK_TOKEN, PARK_API and PARK_API_HOSTKEY on the master, \"Secrets\" page): " + OPERATOR)
        if not re.fullmatch(r"[A-Za-z0-9_.~+/=-]{16,512}", token):
            stop(name, "PARK_TOKEN is not a talixio-cli token: " + OPERATOR)
        self.token = token
        try:
            raw = base64.b64decode(key, validate=True)
        except ValueError:
            stop(name, "PARK_SSH_KEY must be the private key file encoded with base64 on one line: " + OPERATOR)
        self.work = tempfile.mkdtemp(prefix="park-")
        atexit.register(shutil.rmtree, self.work, True)
        self.key = self._file("key", raw)

    def _where(self, setting):
        """A `user@host[:port]` setting and its host key, or (None, None) when the operator left it out."""
        value, hostkey = os.environ.get(setting, ""), os.environ.get(setting + "_HOSTKEY", "")
        if not value and not hostkey:
            return None, None
        m = WHERE.fullmatch(value)
        if not m or not 1 <= int(m.group(3) or 22) <= 65535:
            stop(self.name, f"{setting} must be user@host or user@host:port: " + OPERATOR)
        if not HOSTKEY.fullmatch(hostkey):
            stop(self.name, f"{setting}_HOSTKEY must be that machine's public host key (\"ssh-ed25519 AAAA...\"): " + OPERATOR)
        return (m.group(1), m.group(2), m.group(3) or "22"), hostkey

    def _file(self, name, content):
        path = os.path.join(self.work, name)
        with os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), "wb") as f:
            f.write(content)
        return path

    def _ssh(self, target, hostkey, jump=None, jump_key=None):
        """An ssh command line up to its host: a configuration of our own, each host known by its pinned key alone."""
        hosts = [("target", target, hostkey)] + ([("jump", jump, jump_key)] if jump else [])
        # HostKeyAlias: the pinned key is looked up under our own name, never under an address two machines may share
        self._file("known", "".join(f"park-{alias} {k}\n" for alias, _, k in hosts).encode())
        lines = []
        for alias, (user, host, port), _ in hosts:
            lines += [f"Host park-{alias}", f"  HostName {host}", f"  User {user}", f"  Port {port}", f"  HostKeyAlias park-{alias}",
                      "  ProxyJump " + ("park-jump" if jump and alias == "target" else "none")]
        lines += ["Host *", f"  IdentityFile {self.key}", "  IdentitiesOnly yes", f"  UserKnownHostsFile {self.work}/known",
                  "  GlobalKnownHostsFile /dev/null", "  StrictHostKeyChecking yes", "  UpdateHostKeys no", "  BatchMode yes",
                  "  ForwardAgent no", "  ForwardX11 no", "  ClearAllForwardings yes", "  ConnectTimeout 20",
                  "  ServerAliveInterval 30", "  LogLevel ERROR"]
        return ["ssh", "-F", self._file("config", ("\n".join(lines) + "\n").encode())]

    def _env(self):
        return {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "HOME": self.work, "LC_ALL": "C.UTF-8"}

    def call(self, method, path, body=None):
        """One request to the API. Returns its data; a refusal stops with the reason talixio-debian gave."""
        ours, theirs = socket.socketpair()
        ours.settimeout(60)
        try:
            pipe = subprocess.Popen(self._ssh(self.api, self.api_key) + ["-W", f"127.0.0.1:{API_PORT}", "--", "park-target"],
                                    stdin=theirs, stdout=theirs, stderr=subprocess.PIPE, env=self._env())
        except OSError as e:
            stop(self.name, f"ssh cannot start here ({e})")
        theirs.close()
        link = http.client.HTTPConnection("127.0.0.1", API_PORT)
        link.sock = ours
        status, raw = 0, b""
        try:
            headers = {"Authorization": f"Bearer {self.token}", "Accept": "application/json", "Connection": "close"}
            if body is not None:
                headers["Content-Type"] = "application/json"
            link.request(method, path, None if body is None else json.dumps(body), headers)
            answer = link.getresponse()
            status, raw = answer.status, answer.read(2_000_000)
        except (OSError, http.client.HTTPException):
            pass
        finally:
            ours.close()
            pipe.terminate()
            said = plain(pipe.communicate()[1], 2000).strip()
        if status == 0:
            stop(self.name, f"talixio-debian does not answer on the admin machine (its address, the key given for it, its host key, or its service): {OPERATOR}. "
                 + ("What was asked may have been taken into account: read park-status before asking again.\n" if body is not None else "\n") + said)
        try:
            answer = json.loads(raw)
            if status in (200, 202) and answer["success"] is True:
                return answer["data"]
            error = answer.get("error") or {}
            reason = f"{error.get('message', '')} ({error.get('code', status)})" if isinstance(error, dict) else str(error)
        except (ValueError, KeyError, TypeError, AttributeError):
            reason = f"an answer this command cannot read (HTTP {status})"
        if status in (401, 403):
            reason += ": the park's token is refused, " + OPERATOR
        stop(self.name, "refused by talixio-debian: " + plain(reason, 1000))

    def overview(self):
        return self.call("GET", "/api/v1/park")

    def machine(self, name):
        for m in self.overview()["machines"]:
            if m["name"] == name:
                return m
        stop(self.name, f"no machine {name} in the park (park-status lists them)")

    def on(self, name, remote, data=None, timeout=1500):
        """Runs `remote` on a ready machine. Returns (exit code, raw output)."""
        m = self.machine(name)
        if m["state"] != "ready":
            stop(self.name, f"{name} is not ready: {m['state']}" + (f" ({plain(m['error'], 500)})" if m.get("error") else ""))
        account, address, hostkey = str(m["account"]), str(m["ip"]), str(m["host_key"])
        try:
            private = any(ipaddress.IPv4Address(address) in ipaddress.ip_network(n) for n in ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"))
        except ValueError:
            private = False
        if not private or not HOSTKEY.fullmatch(hostkey) or not WHERE.fullmatch(f"{account}@{address}"):
            stop(self.name, "talixio-debian gave no usable address, account or host key for this machine: " + OPERATOR)
        jump, jump_key = self._where("PARK_JUMP")
        argv = self._ssh((account, address, "22"), hostkey, jump, jump_key) + ["-T", "--", "park-target", remote]
        try:
            p = subprocess.run(argv, input=b"" if data is None else data, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=timeout, env=self._env())
        except subprocess.TimeoutExpired:
            stop(self.name, f"the machine did not finish within {timeout} s; what was started may still run there")
        except OSError as e:
            stop(self.name, f"ssh cannot start here ({e})")
        if p.returncode == 255:
            stop(self.name, f"{name} cannot be reached over ssh, or the command itself ended with 255:\n" + plain(p.stdout, 2000))
        return p.returncode, p.stdout


def show(m):
    """A machine in a few words. Its purpose is what an agent wrote."""
    end = f"kept by {m['kept_by']}, no end date" if m.get("kept_by") else f"until {m['expires_at']}"
    line = f"- {m['name']}: {m['state']}, {m['size']} ({m['cpu_cores']} cores, {m['ram_gb']} GB, disk {m['storage_gb']} GB), {end}. For: {m['purpose']}"
    line += f" [mission {m['mission']}]" if m.get("mission") else ""
    line += f"\n  error: {m['error']}" if m.get("error") else ""
    return plain(line, 2000)
