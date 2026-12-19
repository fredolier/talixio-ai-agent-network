"""Shared by the debian pack's commands: one ssh connection to the fleet's admin machine (an instance of talixio-debian),
with the key, the address and the host key the operator gave to these commands alone. Nothing else of ssh: no config
file, no agent forwarding, no other host key accepted. The key lives in a private temporary directory removed at exit.
What the admin machine prints is capped and made printable."""
import atexit, base64, os, re, shlex, shutil, subprocess, sys, tempfile

MACHINE = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]{0,79}")
OUT_LIMIT = 60000


def stop(name, why):
    sys.exit(f"{name}: {why}")


def plain(text, limit=OUT_LIMIT):
    text = text if isinstance(text, str) else text.decode("utf-8", "replace")
    cleaned = "".join(c if (c.isprintable() or c in "\n\t") else " " for c in text)
    if len(cleaned) > limit:
        cleaned = cleaned[:limit] + f"\n[... cut at {limit} characters]"
    return cleaned


def command_text(name, value):
    """One shell command line, as the person will read it in the approval: printable, one line, bounded."""
    if not value or len(value) > 2000 or not all(c.isprintable() for c in value) or value != value.strip():
        stop(name, "the command is one printable line of at most 2000 characters, without leading or trailing spaces")
    if "   " in value:
        # a run of spaces could push the rest of the line out of the approval's sight
        stop(name, "the command has no run of three spaces or more (the person must see all of it at a glance)")
    if len(value) > 500:
        stop(name, "the command is at most 500 characters, as the approval shows it whole")
    return value


def _connection(name):
    key = os.environ.get("DEBIAN_SSH_KEY", "")
    where = os.environ.get("DEBIAN_SSH_HOST", "")
    hostkey = os.environ.get("DEBIAN_SSH_HOSTKEY", "")
    if not key or not where or not hostkey:
        stop(name, "the admin machine was not given to this command (the operator adds DEBIAN_SSH_KEY, DEBIAN_SSH_HOST and DEBIAN_SSH_HOSTKEY on the master, \"Secrets\" page): this is for the operator, not for you")
    m = re.fullmatch(r"([a-z_][a-z0-9_-]{0,31})@([A-Za-z0-9][A-Za-z0-9.-]{0,252})(?::([0-9]{1,5}))?", where)
    if not m:
        stop(name, "DEBIAN_SSH_HOST must be user@host or user@host:port")
    if not re.fullmatch(r"(ssh-ed25519|ssh-rsa|ecdsa-sha2-nistp(256|384|521)) [A-Za-z0-9+/=]{40,1000}", hostkey):
        stop(name, "DEBIAN_SSH_HOSTKEY must be the public key of the admin machine (\"ssh-ed25519 AAAA...\", as printed by ssh-keyscan, without the host name)")
    user, host, port = m.group(1), m.group(2), m.group(3) or "22"
    try:
        raw = base64.b64decode(key, validate=True)
    except ValueError:
        stop(name, "DEBIAN_SSH_KEY must be the private key file encoded with base64 on one line")
    work = tempfile.mkdtemp(prefix="debian-")
    atexit.register(shutil.rmtree, work, True)
    keyfile = os.path.join(work, "key")
    fd = os.open(keyfile, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "wb") as f:
        f.write(raw)
    known = os.path.join(work, "known")
    with open(known, "w") as f:
        f.write((host if port == "22" else f"[{host}]:{port}") + " " + hostkey + "\n")
    return ["ssh", "-F", "/dev/null", "-i", keyfile, "-o", "IdentitiesOnly=yes", "-o", f"UserKnownHostsFile={known}",
            "-o", "GlobalKnownHostsFile=/dev/null", "-o", "StrictHostKeyChecking=yes", "-o", "BatchMode=yes",
            "-o", "ForwardAgent=no", "-o", "ForwardX11=no", "-o", "ClearAllForwardings=yes", "-o", "ConnectTimeout=20",
            "-o", "ServerAliveInterval=30", "-o", "LogLevel=ERROR", "-p", port, "-l", user, "--", host]


def remote(name, script, args, timeout=110):
    """Runs a script of this pack on the admin machine, its arguments quoted one by one. Returns (exit code, output)."""
    argv = _connection(name) + ["bash -s -- " + " ".join(shlex.quote(a) for a in args)]
    try:
        p = subprocess.run(argv, input=script.encode(), stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=timeout,
                           env={"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "HOME": tempfile.gettempdir(), "LC_ALL": "C.UTF-8"})
    except subprocess.TimeoutExpired:
        stop(name, f"the admin machine did not finish within {timeout} s")
    except OSError as e:
        stop(name, f"ssh cannot start here ({e})")
    if p.returncode == 255:
        stop(name, "the admin machine cannot be reached (its address, the key given for it, or the key it must show): this is for the operator, not for you\n" + plain(p.stdout, 2000))
    return p.returncode, plain(p.stdout)


# The journal on the admin machine: one line per simulation and per run, tab-separated (time, kind, sha256 of the
# command, detail). A run looks there for a simulation of the very same command, newer than its last run.
JOURNAL = r'''
journal_dir="$HOME/.talixio-fleet"
journal="$journal_dir/journal.tsv"
( umask 077; mkdir -p "$journal_dir" ) || { echo "cannot write the journal in $journal_dir"; exit 4; }
note() { printf '%s\t%s\t%s\t%s\n' "$(date +%s)" "$1" "$2" "$3" >> "$journal"; }
'''
