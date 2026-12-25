#!/usr/bin/env bash
# Checks a Fleet setup end to end, from the master, and says what is wrong: the service, the
# version, the packs, the assistant's token, the secrets, the code sessions' machine over ssh,
# Docker there, and each project on the forge (the token may push branches, main is protected).
# Run as root on the master. Changes nothing; sends nothing to a model.
set -uo pipefail
SETUP="${FLEET_SETUP:-/root/fleet-setup}"
STATE="${FLEET_STATE:-/var/lib/talixio/.talixio}"
URL="${FLEET_URL:-https://127.0.0.1:7700}"
EXE="${FLEET_EXE:-/opt/talixio/talixio-agent}"
ACCOUNT="${FLEET_ACCOUNT:-talixio-agent}"
exec python3 -I - "$SETUP" "$STATE" "$URL" "$EXE" "$ACCOUNT" <<'PY'
import base64, json, os, re, shutil, ssl, subprocess, sys, tempfile, urllib.error, urllib.parse, urllib.request

setup, state, url, exe, account = sys.argv[1:6]
NEED = (0, 41, 0)
bad = 0


def report(ok, what, fix=""):
    global bad
    bad += 0 if ok else 1
    print(("ok   " if ok else "FAIL ") + what + ("" if ok or not fix else f"\n     → {fix}"))
    return ok


def run(*cmd, env=None, timeout=60):
    try:
        p = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout, env=env)
        return p.returncode, (p.stdout + p.stderr).strip()
    except (OSError, subprocess.TimeoutExpired) as e:
        return 1, str(e)


def call(path, token, base=url, insecure=True):
    ctx = ssl.create_default_context()
    if insecure:
        ctx.check_hostname, ctx.verify_mode = False, ssl.CERT_NONE
    req = urllib.request.Request(base + path, headers={"Authorization": f"Bearer {token}", "Accept": "application/json", "User-Agent": "fleet-check"})
    try:
        with urllib.request.urlopen(req, context=ctx, timeout=20) as r:
            return r.status, json.loads(r.read() or b"{}")
    except urllib.error.HTTPError as e:
        return e.code, {}
    except Exception as e:
        return 0, {"error": str(e)}


env = {}
if os.path.exists(f"{setup}/fleet.env"):
    for line in open(f"{setup}/fleet.env", encoding="utf-8"):
        line = line.strip()
        if line and not line.startswith("#") and "=" in line:
            k, v = line.split("=", 1)
            env[k.strip()] = v.strip()

print("== The master")
service = "talixio-fleet"
if shutil.which("systemctl") and url.startswith("https://127.0.0.1"):
    # talixio-agent before 0.72.0
    if not os.path.exists("/etc/systemd/system/talixio-fleet.service"):
        service = "talixio-agent"
    code, _ = run("systemctl", "is-active", service)
    report(code == 0, "the master's service is active", f"journalctl -u {service} -n 50")
    # hidden by the master's until 0.72.0. Said, not counted: it may be stopped on purpose
    if service != "talixio-agent" and run("systemctl", "cat", "talixio-agent")[0] == 0 and run("systemctl", "is-enabled", "talixio-agent")[0] != 0:
        print("note Talixio Backup's agent (service talixio-agent) does not start with this machine: sudo systemctl enable --now talixio-agent")
code, out = run(exe, "--version")
m = re.search(r"(\d+)\.(\d+)\.(\d+)", out)
report(bool(m) and tuple(map(int, m.groups())) >= NEED, f"version {out}", "run fleet-master.sh again (it installs %d.%d.%d or newer)" % NEED)
as_master = ["runuser", "-u", account, "--"] if os.geteuid() == 0 and run("id", account)[0] == 0 else []
# read by the master's own account: a link in its folder would otherwise have root read any file for it
code, token = run(*as_master, "cat", f"{state}/api-token")
token = token if code == 0 else ""
code, _ = call("/api/health", token)
report(code == 200, f"answers on {url}", f"the service is not listening: journalctl -u {service} -n 50")
code, out = run(exe, "pack", "verify")
for p in ("code", "assistant", "watch", "oversight", "publish", "infra", "prospect", "staffing", "debian", "park"):
    report(code == 0 and re.search(rf"\b{p}\b", out) is not None, f"pack {p} installed and intact", f"sudo {exe} pack install {p} --replace && sudo systemctl restart {service}")
code, out = run(*as_master, exe, "token", "list", "--state-dir", state)
report(code == 0 and re.search(r"^assistant\tapprove", out, re.M) is not None, "token « assistant » (scope approve) for the assistant", "fleet-master.sh makes it")
code, models = call("/api/models", token)
active = [m for m in (models.get("models") or []) if isinstance(m, dict) and m.get("active", True)] if code == 200 else []
report(code == 200 and (models.get("default") or active), "a model is connected for the master", "master's web interface → Models: connect a provider (Mistral, Anthropic…)")
try:
    import tomllib
    with open("/etc/talixio/talixio.toml", "rb") as f:
        caps = tomllib.load(f).get("capabilities", {})
    work = [d for d in caps.get("fs_write", []) if d in caps.get("fs_read", []) and os.path.isdir(d)]
except Exception:
    work = []
report(bool(work), "the master has a work folder for its team (a code session's brief is a file)",
       "run fleet-master.sh again, or add [capabilities] fs_read and fs_write = [\"/var/lib/talixio/work\"] to /etc/talixio/talixio.toml, create that folder for talixio-agent, restart talixio-agent")

print("\n== Secrets")
code, vault = call("/api/secrets", token)
names = {s.get("name"): s for s in vault.get("secrets", [])} if code == 200 else {}
for n in ("code-image-ssh", "code-start-ssh", "code-start-git", "code-start-claude", "code-status-ssh", "code-wait-ssh", "code-result-ssh", "code-stop-ssh", "code-repos-git",
          "code-worker-status-ssh", "code-take-ssh", "code-take-git", "code-try-ssh", "code-send-ssh", "code-send-git"):
    s = names.get(n)
    report(bool(s) and s.get("enabled") and not s.get("stale"), f"secret {n}", "sudo bash fleet-secrets.sh" if not s else "open it on the Secrets page and save it (the command changed)")

print("\n== The code sessions' machine")
report(shutil.which("docker") is not None, "the docker client on the master (the code pack drives the sessions' Docker over ssh)",
       "sudo apt-get install docker-cli (Debian 13), or run fleet-master.sh again")
host, hostkey = env.get("CODE_SSH_HOST", ""), env.get("CODE_SSH_HOSTKEY", "")
if report(bool(host and hostkey and "…" not in hostkey), "CODE_SSH_HOST and CODE_SSH_HOSTKEY in fleet.env", "copy them from what fleet-sessions-host.sh printed"):
    host, _, hop = host.partition(",")          # a host to go through, after a comma (fleet-jump-host.sh)
    hostkey, _, hopkey = hostkey.partition(",")
    form = r"([^@\s,]+)@([^:\s,]+)(?::(\d+))?"
    mm = re.fullmatch(form, host)
    hm = re.fullmatch(form, hop) if hop else None
    if report(bool(mm) and (not hop or (bool(hm) and bool(hopkey))), f"address {host}" + (f" through {hop}" if hop else ""),
              "user@host or user@host:port, then ,user@host[:port] and a second host key if the master goes through another host"):
        user, name, port = mm.group(1), mm.group(2), mm.group(3) or "22"
        with tempfile.TemporaryDirectory() as t:
            kh = f"{t}/known_hosts"
            line = lambda n, p, k: (f"[{n}]:{p} " if p != "22" else f"{n} ") + k + "\n"
            open(kh, "w").write(line(name, port, hostkey) + (line(hm.group(2), hm.group(3) or "22", hopkey) if hm else ""))
            opts = ["-i", f"{setup}/fleet-code", "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=yes", "-o", f"UserKnownHostsFile={kh}", "-o", "ConnectTimeout=10"]
            jump = []
            if hm:
                inner = " ".join(["ssh", *opts, "-p", hm.group(3) or "22", "-W", "%h:%p", f"{hm.group(1)}@{hm.group(2)}"])
                jump = ["-o", f"ProxyCommand={inner}"]
            base = ["ssh", *opts, *jump, "-p", port, f"{user}@{name}"]
            code, out = run(*base, "docker", "info", "--format", "'{{.ServerVersion}} {{.MemTotal}} {{.NCPU}}'", timeout=30)  # ssh joins the words: quoted for the remote shell
            if report(code == 0, f"ssh {user}@{name}:{port} with the master's key, host key checked, Docker answers",
                      "host key changed?" if "REMOTE HOST IDENTIFICATION" in out else (out.splitlines() or ["no answer"])[-1][:200]):
                ver, mem, ncpu = (out.split() + ["?", "0", "0"])[:3]
                gb = int(mem) // 2**30 if mem.isdigit() else 0
                par = int(env.get("CODE_MAX_PARALLEL", "2") or 2)
                report(gb >= 4 * par, f"Docker {ver}, {gb} GB, {ncpu} CPUs for {par} session(s) at once", f"lower CODE_MAX_PARALLEL to {max(1, (gb - 2) // 4)}")
                # the pack's version names its image: the one of another version is not used
                try:
                    pack = re.search(r'^version = "([0-9a-z.-]+)"$', open(f"{os.path.dirname(exe)}/packs/code/pack.toml", encoding="utf-8").read(), re.M).group(1)
                except (OSError, AttributeError):
                    pack = "?"
                code, out = run(*base, "docker", "images", "talixio-code", "--format", "{{.Tag}}", timeout=30)
                report(code == 0 and pack in out.split(), f"the sessions' image is built (talixio-code:{pack})", "ask the master once: « run code-image »")

print("\n== Projects on the forge")
gt = env.get("CODE_GIT_TOKEN", "")


def git_token(project, host):
    """The project's own token, then its forge's: as git_token in packs/code/project.sh."""
    if "=" not in gt:
        return gt
    tokens = dict(item.partition("=")[::2] for item in gt.split(";") if item)
    return tokens.get(project) or tokens.get(host) or ""


github = os.environ.get("FLEET_GITHUB_API", "https://api.github.com")   # another address for the tests only
gitlab = os.environ.get("FLEET_GITLAB_API", "")   # the same; empty: the project's own GitLab
for item in filter(None, env.get("CODE_PROJECTS", "").split(";")):
    pname, _, repo = item.partition("=")
    if "/*" in repo:   # a whole account: asked as the sessions will
        command = f"{os.path.dirname(exe)}/packs/code/code-repos"
        done = subprocess.run([command], env={"PATH": "/usr/bin:/bin", "TALIXIO_AGENT": exe, "CODE_PROJECTS": item, "CODE_GIT_TOKEN": gt}, capture_output=True, text=True, timeout=120)
        count = len(done.stdout.split("\n")) if done.stdout.strip() else 0
        report(done.returncode == 0 and count > 0, f"{pname}: {count} repositories open to sessions", (done.stderr.strip() or "the git token sees no repository of that account")[:300])
        continue
    repo, _, rules = repo.partition("|")   # the project's rules follow its address (packs/code/project.sh)
    host = repo.removeprefix("https://").partition("/")[0]
    token = git_token(pname, host)
    if not report(bool(token), f"{pname}: a git token is given for it", f"in CODE_GIT_TOKEN: {pname}=<token> or {host}=<token>, separated by ;"):
        continue
    if host == "gitlab.com" or "gitlab" in rules.split("|"):
        path = urllib.parse.quote(repo.strip().rstrip("/").removeprefix(f"https://{host}/").removesuffix(".git"), safe="")
        base = (gitlab or f"https://{host}") + "/api/v4"
        code, info = call(f"/projects/{path}", token, base=base, insecure=False)
        if not report(code == 200, f"{pname}: the git token reads its GitLab project",
                      f"{host} did not answer: {info.get('error', '')[:200]}" if code == 0 else "a project token with the scopes api and write_repository"):
            continue
        branch = info.get("default_branch") or "main"
        code, b = call(f"/projects/{path}/repository/branches/{urllib.parse.quote(branch, safe='')}", token, base=base, insecure=False)
        report(code == 200 and b.get("protected"), f"{pname}: {branch} is protected", f"GitLab → Settings → Repository → Protected branches: {branch}")
        report(not b.get("can_push", False), f"{pname}: the token cannot push to {branch}", f"GitLab → Protected branches → {branch}: allowed to push, no one; or give the token the role Developer")
        continue
    gh = re.fullmatch(r"https://github\.com/([^/\s]+)/([^/\s]+?)(?:\.git)?/?", repo.strip())
    if not gh:
        report(True, f"{pname}: neither on github.com nor a GitLab, not checked here ({repo})")
        continue
    o, r = gh.groups()
    code, info = call(f"/repos/{o}/{r}", token, base=github, insecure=False)
    if not report(code == 200, f"{pname}: the git token reads {o}/{r}", "a token with access to this repository (contents: read and write)"):
        continue
    perms = info.get("permissions") or {}
    report(perms.get("push", True), f"{pname}: the token may push branches", "give the token « contents: write » on this repository")
    branch = info.get("default_branch", "main")
    code, b = call(f"/repos/{o}/{r}/branches/{branch}", token, base=github, insecure=False)
    report(code == 200 and b.get("protected"), f"{pname}: {branch} is protected (no direct push)", f"GitHub → {o}/{r} → Settings → Branches (or Rules): protect {branch}, require a pull request")
ct = env.get("CODE_CLAUDE_TOKEN", "")
report(ct.startswith("sk-ant-oat"), "CODE_CLAUDE_TOKEN looks like a Claude Code token (sk-ant-oat…)", "on your own machine: claude setup-token")

print("\n" + ("All good: ask the assistant for a first mission." if not bad else f"{bad} thing(s) to fix, then run fleet-check.sh again."))
sys.exit(1 if bad else 0)
PY
