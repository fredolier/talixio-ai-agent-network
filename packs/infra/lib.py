"""Shared by the infra pack's commands: one read on the fleet's collector (talixio-monit, talixio-debian), with a read-only
token the operator gives to these commands alone. Https only (or http on this machine), no redirect followed, the answer
capped, every text made printable."""
import json, os, re, sys, urllib.error, urllib.parse, urllib.request

HOST = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]{0,79}")


def stop(name, why):
    sys.exit(f"{name}: {why}")


def plain(value, limit=200):
    text = "" if value is None else str(value)
    return "".join(c if c.isprintable() else " " for c in text)[:limit]


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def get(name, path):
    url = os.environ.get("INFRA_MONIT_URL", "").rstrip("/")
    token = os.environ.get("INFRA_MONIT_TOKEN", "")
    if not url or not token:
        stop(name, "the fleet's collector was not given to this command (the operator adds INFRA_MONIT_TOKEN and INFRA_MONIT_URL on the master, \"Secrets\" page)")
    if not re.fullmatch(r"https://[a-z0-9.-]+(:\d{1,5})?(/[\x21-\x7e]*)?|http://(127\.0\.0\.1|localhost|\[::1\])(:\d{1,5})?(/[\x21-\x7e]*)?", url):
        stop(name, "INFRA_MONIT_URL must be an https address (or http on this machine)")
    request = urllib.request.Request(url + path, headers={"Authorization": f"Bearer {token}", "Accept": "application/json", "User-Agent": "talixio-agent-infra/1"})
    try:
        with urllib.request.build_opener(NoRedirect).open(request, timeout=30) as response:
            data = response.read(2 * 1024 * 1024 + 1)
    except urllib.error.HTTPError as e:
        if e.code == 404:
            return None
        stop(name, {401: "the collector refused the token", 403: "the collector refused the token"}.get(e.code, f"the collector answered {e.code}"))
    except (urllib.error.URLError, OSError) as e:
        stop(name, f"the collector cannot be reached ({getattr(e, 'reason', e)})")
    try:
        d = json.loads(data[:2 * 1024 * 1024])
    except ValueError:
        stop(name, "the answer is not JSON")
    d = d.get("data", d) if isinstance(d, dict) else d
    return d


def host_arg(name, argv):
    if len(argv) > 2:
        stop(name, f"usage: {name} [machine]")
    if len(argv) == 2:
        if not HOST.fullmatch(argv[1]):
            stop(name, "a machine is named with letters, digits, . _ - (as infra-state lists them)")
        return argv[1]
    return ""


def by_name(name, host):
    h = get(name, "/api/v1/hosts/by-name/" + urllib.parse.quote(host, safe=""))
    if not isinstance(h, dict):
        stop(name, f"no machine named {host} reports to the collector (infra-state lists them)")
    return h


def ago(seconds):
    if not isinstance(seconds, int) or seconds < 0:
        return "never reported"
    if seconds < 120:
        return "just now"
    if seconds < 7200:
        return f"{seconds // 60} min ago"
    if seconds < 172800:
        return f"{seconds // 3600} h ago"
    return f"{seconds // 86400} days ago"
