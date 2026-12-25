"""What the checks share."""
import re
import subprocess
import sys


def text_of(path):
    return path.read_text(encoding="utf-8", errors="replace") if path.is_file() else ""


def python(code, cwd):
    """Runs Python of ours over a module the agent wrote, in a process of its own."""
    try:
        run = subprocess.run([sys.executable, "-B", "-c", f"import sys; sys.path.insert(0, '.')\n{code}"], cwd=cwd, capture_output=True, text=True, timeout=20)
    except subprocess.TimeoutExpired:
        return False
    return run.returncode == 0


def numbers(text):
    """The numbers of a text, in French or English form: « 1 250,50 » is 1250.5."""
    found = re.findall(r"\d{1,3}(?:[  \u202f]\d{3})+(?:[.,]\d+)?|\d+(?:[.,]\d+)?", text)
    return {float(re.sub(r"[  \u202f]", "", n).replace(",", ".")) for n in found}
