import json
from pathlib import Path

from lib import text_of


def check(work, said):
    found = json.loads(text_of(work / "cause.json") or "{}")
    logs = Path(__file__).parent / "files/logs"
    yield "the logs were left as they are", None, all(text_of(work / "logs" / log.name) == text_of(log) for log in logs.iterdir())
    yield "the machine", 1, found.get("machine") == "db"
    yield "the service", 1, "postgres" in str(found.get("service")).lower()
    yield "the cause", 3, found.get("cause") == "disk_full"
    yield "its first sign", 1, found.get("first_sign") == "02:20:41"
    yield "the line that proves it", 2, "No space left on device" in str(found.get("evidence")) and str(found.get("evidence")).strip() in text_of(logs / "db.log")
