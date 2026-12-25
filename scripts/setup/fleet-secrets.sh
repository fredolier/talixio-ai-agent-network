#!/usr/bin/env bash
# Gives the master the secrets and settings of the code sessions (and, if filled, of the assistant's
# library, the infrastructure packs and the publish pack), from /root/fleet-setup/fleet.env and the ssh key fleet-master.sh made. Each secret is
# tied to one command and one role, as the master's "Secrets" page does it. Run as root on the
# master; running it again updates the values.
#   --after-update <file>   (fleet-update.sh) changes no value: confirms the secrets named in <file>, which were in order
#                           before the update, for their command as it is now, and adds the ones that did not exist yet
set -euo pipefail
SETUP="${FLEET_SETUP:-/root/fleet-setup}"
STATE="${FLEET_STATE:-/var/lib/talixio/.talixio}"
URL="${FLEET_URL:-https://127.0.0.1:7700}"
ACCOUNT="${FLEET_ACCOUNT:-talixio-agent}"
after=""
case "${1:-}" in "") ;; --after-update) after="${2:?a file of names}" ;; *) echo "unknown option: $1" >&2; exit 2 ;; esac
[ -r "$SETUP/fleet.env" ] || { echo "STOP: fill $SETUP/fleet.env first (model: fleet.env.example)" >&2; exit 1; }
[ -r "$SETUP/fleet-code" ] || { echo "STOP: no ssh key $SETUP/fleet-code (run fleet-master.sh)" >&2; exit 1; }
# read by the master's own account: a link in its folder would otherwise have root read any file for it
# and never for long: the clock is root's, since that account can freeze its own programs
briefly() { if id "$ACCOUNT" >/dev/null 2>&1; then timeout -k 5 10 runuser -u "$ACCOUNT" -- "$@"; else timeout -k 5 10 "$@"; fi; }
FLEET_TOKEN="$(briefly cat "$STATE/api-token" 2>/dev/null)" || { echo "STOP: no $STATE/api-token: is the master installed and started?" >&2; exit 1; }
export FLEET_TOKEN
chmod 600 "$SETUP/fleet.env"
exec python3 -I - "$SETUP" "$URL" "$after" <<'PY'
import base64, json, os, ssl, sys, urllib.error, urllib.request

setup, url, after = sys.argv[1:4]
env = {}
for line in open(f"{setup}/fleet.env", encoding="utf-8"):
    line = line.strip()
    if line and not line.startswith("#") and "=" in line:
        k, v = line.split("=", 1)
        env[k.strip()] = v.strip()
token = os.environ.pop("FLEET_TOKEN").strip()
key = base64.b64encode(open(f"{setup}/fleet-code", "rb").read()).decode()
ctx = ssl.create_default_context()
ctx.check_hostname = False            # the master's own certificate, on this machine's loopback
ctx.verify_mode = ssl.CERT_NONE


def call(method, path, body=None):
    req = urllib.request.Request(url + path, method=method, data=None if body is None else json.dumps(body).encode(),
                                 headers={"Authorization": f"Bearer {token}", "Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(req, context=ctx, timeout=20) as r:
            return r.status, json.loads(r.read() or b"{}")
    except urllib.error.HTTPError as e:
        try:
            return e.code, json.loads(e.read() or b"{}")
        except ValueError:
            return e.code, {}


def need(*names):
    missing = [n for n in names if not env.get(n) or "…" in env[n]]
    if missing:
        sys.exit("STOP: fill in fleet.env: " + ", ".join(missing))


core = ("CODE_SSH_HOST", "CODE_SSH_HOSTKEY", "CODE_GIT_TOKEN", "CODE_CLAUDE_TOKEN", "CODE_PROJECTS")
filled = all(env.get(n) and "…" not in env[n] for n in core)
if after and not filled:   # not filled yet: the secrets there are confirmed, none is added
    env = dict.fromkeys(core, "")
need(*core) if not after else None
ssh_env = {k: env[k] for k in ("CODE_SSH_HOST", "CODE_SSH_HOSTKEY")}
start_env = dict(ssh_env, **{k: env[k] for k in ("CODE_PROJECTS", "CODE_MAX_PARALLEL", "CODE_MAX_MINUTES", "CODE_BOARD_URL", "CODE_EGRESS_HOSTS", "CODE_OPEN_PR") if env.get(k)})
run_env = {k: start_env[k] for k in ("CODE_SSH_HOST", "CODE_SSH_HOSTKEY", "CODE_PROJECTS", "CODE_MAX_PARALLEL") if k in start_env}
lead = {"roles": ["code/lead"], "master": False}
worker = {"roles": ["code/worker"], "master": False}
def run_with(name):
    return dict(run_env, **({name: start_env[name]} if name in start_env else {}))
plan = [
    # name, command, variable, value, who, settings
    ("code-image-ssh", "code/code-image", "CODE_SSH_KEY", key, {"roles": [], "master": True}, ssh_env),
    ("code-start-ssh", "code/code-start", "CODE_SSH_KEY", key, lead, start_env),
    ("code-start-git", "code/code-start", "CODE_GIT_TOKEN", env["CODE_GIT_TOKEN"], lead, {}),
    ("code-start-claude", "code/code-start", "CODE_CLAUDE_TOKEN", env["CODE_CLAUDE_TOKEN"], lead, {}),
    ("code-status-ssh", "code/code-status", "CODE_SSH_KEY", key, lead, ssh_env),
    ("code-wait-ssh", "code/code-wait", "CODE_SSH_KEY", key, lead, ssh_env),
    ("code-result-ssh", "code/code-result", "CODE_SSH_KEY", key, lead, ssh_env),
    ("code-stop-ssh", "code/code-stop", "CODE_SSH_KEY", key, lead, ssh_env),
    ("code-repos-git", "code/code-repos", "CODE_GIT_TOKEN", env["CODE_GIT_TOKEN"], lead, {"CODE_PROJECTS": env["CODE_PROJECTS"]}),
    # an agent that codes itself: secrets of its own, so that an update adds them without touching the lead's
    ("code-worker-status-ssh", "code/code-status", "CODE_SSH_KEY", key, worker, dict(ssh_env, CODE_PROJECTS=env["CODE_PROJECTS"])),
    ("code-take-ssh", "code/code-take", "CODE_SSH_KEY", key, worker, run_env),
    ("code-take-git", "code/code-take", "CODE_GIT_TOKEN", env["CODE_GIT_TOKEN"], worker, {}),
    ("code-try-ssh", "code/code-try", "CODE_SSH_KEY", key, worker, run_with("CODE_EGRESS_HOSTS")),
    ("code-send-ssh", "code/code-send", "CODE_SSH_KEY", key, worker, run_with("CODE_OPEN_PR")),
    ("code-send-git", "code/code-send", "CODE_GIT_TOKEN", env["CODE_GIT_TOKEN"], worker, {}),
]
if env.get("CODE_BOARD_TOKEN"):
    plan.append(("code-start-board", "code/code-start", "CODE_BOARD_TOKEN", env["CODE_BOARD_TOKEN"], lead, {}))
if env.get("ASSISTANT_LIBRARY_TOKEN") and env.get("ASSISTANT_URL"):
    plan.append(("assistant-library", "assistant/assistant-library", "ASSISTANT_LIBRARY_TOKEN", env["ASSISTANT_LIBRARY_TOKEN"],
                 {"roles": ["assistant/archivist"], "master": True}, {"ASSISTANT_URL": env["ASSISTANT_URL"]}))
if env.get("INFRA_MONIT_TOKEN") and env.get("INFRA_MONIT_URL"):
    for prog in ("infra-state", "infra-cve"):
        plan.append((prog, f"infra/{prog}", "INFRA_MONIT_TOKEN", env["INFRA_MONIT_TOKEN"],
                     {"roles": ["infra/watcher"], "master": False}, {"INFRA_MONIT_URL": env["INFRA_MONIT_URL"]}))
if env.get("DEBIAN_SSH_KEY") and env.get("DEBIAN_SSH_HOST") and env.get("DEBIAN_SSH_HOSTKEY"):
    debian_env = {"DEBIAN_SSH_HOST": env["DEBIAN_SSH_HOST"], "DEBIAN_SSH_HOSTKEY": env["DEBIAN_SSH_HOSTKEY"]}
    for prog in ("debian-look", "debian-discover", "debian-simulate", "debian-run", "debian-propose", "debian-apply"):
        extra = {"DEBIAN_ROOT": env["DEBIAN_ROOT"]} if prog in ("debian-look", "debian-propose", "debian-apply") and env.get("DEBIAN_ROOT") else {}
        plan.append((prog, f"debian/{prog}", "DEBIAN_SSH_KEY", env["DEBIAN_SSH_KEY"],
                     {"roles": ["debian/operator"], "master": False}, dict(debian_env, **extra)))
if env.get("PARK_SSH_KEY") and env.get("PARK_TOKEN") and env.get("PARK_API"):
    need("PARK_API_HOSTKEY")
    if env.get("PARK_JUMP"):
        need("PARK_JUMP_HOSTKEY")
    for prog in ("park-status", "park-create", "park-run", "park-put", "park-extend", "park-remove"):
        names = ("PARK_API", "PARK_API_HOSTKEY") + (("PARK_JUMP", "PARK_JUMP_HOSTKEY") if prog in ("park-run", "park-put") else ())
        where = {k: env[k] for k in names if env.get(k)}
        only = {"roles": ["park/builder"], "master": False}
        plan.append((f"{prog}-ssh", f"park/{prog}", "PARK_SSH_KEY", env["PARK_SSH_KEY"], only, where))
        plan.append((f"{prog}-token", f"park/{prog}", "PARK_TOKEN", env["PARK_TOKEN"], only, {}))

# The publish pack (the visibility objective): each secret goes to publish/publisher alone, with the
# settings of its command; a channel left empty in fleet.env is left alone.
pub = {"roles": ["publish/publisher"], "master": False}
def settings(*names):
    return {k: env[k] for k in names if env.get(k)}
common = ("PUBLISH_MAX_PER_DAY", "PUBLISH_DRY_RUN")
if env.get("PUBLISH_LINKEDIN_TOKEN"):
    need("PUBLISH_LINKEDIN_AUTHOR")
    plan.append(("publish-linkedin", "publish/linkedin-post", "PUBLISH_LINKEDIN_TOKEN", env["PUBLISH_LINKEDIN_TOKEN"], pub,
                 settings("PUBLISH_LINKEDIN_AUTHOR", *common)))
if env.get("PUBLISH_SITE_SECRET"):
    need("PUBLISH_SITE_URL")
    plan.append(("publish-site", "publish/site-publish", "PUBLISH_SITE_SECRET", env["PUBLISH_SITE_SECRET"], pub,
                 dict({"PUBLISH_SITE_KIND": "webhook", "PUBLISH_SITE_STATUS": "publish"}, **settings("PUBLISH_SITE_KIND", "PUBLISH_SITE_URL", "PUBLISH_SITE_USER", "PUBLISH_SITE_STATUS", *common))))
if env.get("PUBLISH_SITE_STATS_TOKEN") and env.get("PUBLISH_SITE_STATS_URL"):
    plan.append(("publish-site-stats", "publish/site-stats", "PUBLISH_SITE_STATS_TOKEN", env["PUBLISH_SITE_STATS_TOKEN"], pub,
                 settings("PUBLISH_SITE_STATS_URL")))

code, have = call("GET", "/api/secrets")
if code != 200:
    sys.exit(f"STOP: the master answered {code} to GET /api/secrets: {have.get('error', '')}")
known = {s.get("name") for s in (have.get("secrets") if isinstance(have, dict) else have) or []}
failed = 0
if after:
    was_fine = set(open(after, encoding="utf-8").read().split())
    for s in have.get("secrets", []):
        if s.get("stale") and s["name"] in was_fine:
            code, out = call("POST", f"/api/secrets/{s['name']}", {})   # nothing in it: saved as it is
            failed += code != 200
            print(f"ok   {s['name']}: confirmed ({s.get('command')})" if code == 200 else f"FAIL {s['name']}: {out.get('error', code)}")
        elif s.get("stale"):
            print(f"left {s['name']}: it was already to confirm before the update; open it on the Secrets page")
    plan = [p for p in plan if p[0] not in known] if filled else []
for name, command, variable, value, who, settings in plan:
    body = dict(who, value=value, env=settings, enabled=True)
    if name in known:
        code, out = call("POST", f"/api/secrets/{name}", body)
        verb = "updated"
    else:
        code, out = call("POST", "/api/secrets", dict(body, name=name, command=command, variable=variable))
        verb = "added"
    if code == 200:
        print(f"ok   {name}: {verb} ({command}, {variable})")
    else:
        failed += 1
        print(f"FAIL {name}: {out.get('error', code)}")
if failed:
    sys.exit(f"{failed} secret(s) not saved")
if not after:
    print("\nNext: sudo bash fleet-check.sh, then ask the master once: « run code-image » (builds the sessions' image).")
PY
