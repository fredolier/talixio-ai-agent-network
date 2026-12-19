"""Shared by the inventory commands: the operator's address and key, one GET, JSON back."""
import json, os, re, sys, urllib.error, urllib.parse, urllib.request


def stop(name, why):
    sys.exit(f"{name}: {why}")


def base(name):
    url = os.environ.get("INVENTORY_URL", "").rstrip("/")
    key = os.environ.get("INVENTORY_API_KEY", "")
    if not url or not key:
        stop(name, "no inventory was given to this command (the operator adds INVENTORY_API_KEY and INVENTORY_URL on the master, \"Secrets\" page, for the role of this agent)")
    # https, or plain http to this machine only (an inventory behind a local proxy)
    if not re.fullmatch(r"https://[a-z0-9.-]+(:\d{1,5})?(/[\x21-\x7e]*)?|http://(127\.0\.0\.1|localhost|\[::1\])(:\d{1,5})?(/[\x21-\x7e]*)?", url):
        stop(name, "INVENTORY_URL must be an https address (or http on this machine)")
    return url, key


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def get(name, path, query=None):
    url, key = base(name)
    full = f"{url}/api/v1/{path}" + ("?" + urllib.parse.urlencode(query) if query else "")
    request = urllib.request.Request(full, headers={"Authorization": f"Bearer {key}", "Accept": "application/json", "User-Agent": "talixio-agent-inventory/1"})
    try:
        with urllib.request.build_opener(NoRedirect).open(request, timeout=30) as response:
            data = response.read(4 * 1024 * 1024 + 1)
    except urllib.error.HTTPError as e:
        stop(name, {401: "the key was refused", 403: "the key does not allow this", 429: "too many requests: wait a minute"}.get(e.code, f"the inventory answered {e.code}"))
    except (urllib.error.URLError, OSError) as e:
        stop(name, f"the inventory cannot be reached ({getattr(e, 'reason', e)})")
    if len(data) > 4 * 1024 * 1024:
        stop(name, "the answer is too large")
    try:
        return json.loads(data)
    except ValueError:
        stop(name, "the answer is not JSON")


def plain(value, limit=200):
    """Text from a provider's page: printable, one line, bounded."""
    text = "" if value is None else str(value)
    return "".join(c if c.isprintable() else " " for c in text).strip()[:limit]
