"""Shared by the publish pack's commands: the text to publish, read from one plain file; the journal, which holds the cap
of the day and refuses the same text twice; the one request sent, without any redirection."""
import fcntl, json, os, re, stat, sys, time, urllib.error, urllib.request

NAME = os.path.basename(sys.argv[0])
AGENT = "talixio-publish/1"


def stop(why):
    sys.exit(f"{NAME}: {why}")


def plain(value, limit):
    """One line of printable text, cut at the limit."""
    text = "" if value is None else str(value)
    return "".join(c if c.isprintable() else " " for c in text)[:limit]


def web_link(value):
    """The address an answer gives for what was published, or nothing when it is not one."""
    link = str(value or "")
    return link if re.fullmatch(r"https?://[\x21-\x7e]{1,500}", link) else ""


# ---------- the text ----------

def read_file(path, limit, what="the file", operator=None):
    """One descriptor, never a link. The operator's own files ("yes", or "optional") must not be writable by anyone else:
    an agent that could add a line would choose who receives a mail."""
    try:
        fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    except FileNotFoundError:
        if operator == "optional":
            return ""
        stop(f"{what} cannot be opened")
    except OSError:
        stop(f"{what} cannot be opened (a link is refused)")
    info = os.fstat(fd)
    if not stat.S_ISREG(info.st_mode):
        stop(f"{what} is not a plain file")
    if operator and (info.st_mode & 0o022 or info.st_uid not in (0, os.getuid())):
        stop(f"{what} may be changed by someone other than its owner: the operator keeps it closed (chmod go-w)")
    with os.fdopen(fd, "rb") as f:
        data = f.read(limit + 1)
    if len(data) > limit:
        stop(f"{what} is larger than {limit >> 10} KiB")
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        stop(f"{what} is not a text file")


def read_text(path, limit=64 * 1024, tab=" "):
    """The caller's text: printable characters and line ends, nothing else."""
    text = read_file(path, limit).replace("\r\n", "\n").replace("\t", tab)
    return "".join(c if c.isprintable() or c == "\n" else " " for c in text).strip()


# ---------- the journal ----------

def per_day():
    """The operator's cap for each channel."""
    try:
        return int(os.environ.get("PUBLISH_MAX_PER_DAY") or "2")
    except ValueError:
        stop("PUBLISH_MAX_PER_DAY is a number")


class Journal:
    """What went out, one line each. It stays locked until the command ends: two runs cannot both pass the cap."""

    def __init__(self, kind, digest, cap, twice="this very text was already published: nothing is published twice", full=None):
        folder = os.environ.get("PUBLISH_STATE_DIR") or os.path.join(os.path.expanduser("~"), ".talixio-publish")
        os.makedirs(folder, mode=0o700, exist_ok=True)
        self.entry = {"kind": kind, "sha256": digest}
        self.file = open(os.path.join(folder, "journal.jsonl"), "a+", encoding="utf-8")
        fcntl.flock(self.file, fcntl.LOCK_EX)
        self.file.seek(0)
        lines = []
        for line in self.file.read().splitlines()[-2000:]:
            try:
                lines.append(json.loads(line))
            except ValueError:
                pass
        if any(e.get("sha256") == digest for e in lines):
            stop(twice)
        day = time.strftime("%Y-%m-%d", time.gmtime())
        today = sum(1 for e in lines if e.get("kind") == kind and str(e.get("at", "")).startswith(day))
        if today >= cap:
            stop(full or f"{today} {kind} publication(s) already today, the cap the operator set (PUBLISH_MAX_PER_DAY={cap}): try tomorrow")

    def record(self, **what):
        what["at"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
        self.file.write(json.dumps(self.entry | what, ensure_ascii=False) + "\n")
        self.file.flush()


def rehearsal(what):
    """PUBLISH_DRY_RUN=1: everything is checked, nothing is sent nor journaled."""
    if os.environ.get("PUBLISH_DRY_RUN") == "1":
        print(f"not published (PUBLISH_DRY_RUN=1): {what}")
        sys.exit(0)


# ---------- the request ----------

class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def fetch(request, timeout, limit):
    """The answer's headers and first bytes. No redirection: the secret goes to the operator's address or nowhere. An
    address on this machine is never asked of a proxy."""
    proxy = urllib.request.ProxyHandler({}) if request.full_url.startswith("http://") else urllib.request.ProxyHandler()
    with urllib.request.build_opener(NoRedirect, proxy).open(request, timeout=timeout) as answer:
        return answer.headers, answer.read(limit)


def post(url, body, headers, who, refusals, timeout=30):
    """Sends one JSON body (a value, or the bytes that were signed). A refusal ends the command: `refusals` says what a
    status code means here ("{why}": the answer's own message), `who` answered otherwise."""
    data = body if isinstance(body, bytes) else json.dumps(body, ensure_ascii=False).encode()
    request = urllib.request.Request(url, data=data, method="POST", headers={"Content-Type": "application/json", "User-Agent": AGENT} | headers)
    try:
        return fetch(request, timeout, 256 * 1024)
    except urllib.error.HTTPError as e:
        try:
            why = plain(json.loads(e.read(4096)).get("message"), 200)
        except (OSError, ValueError, AttributeError):
            why = ""
        stop(refusals.get(e.code, f"not published: {who} answered {e.code}").replace("{why}", why))
    # the kind of failure only: its words could repeat a secret
    except Exception as e:
        reason = getattr(e, "reason", e)
        stop("not published: " + type(e if isinstance(reason, str) else reason).__name__)


def answer_json(data):
    """The answer as an object; an empty one when it is something else (what was sent is published all the same)."""
    try:
        value = json.loads(data)
    except ValueError:
        return {}
    return value if isinstance(value, dict) else {}
