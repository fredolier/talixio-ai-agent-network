#!/usr/bin/env python3
"""Runs the same tasks through several candidates (a harness and a model) and compares them.

  python3 bench/run.py --candidates bench/candidates.toml --out /tmp/bench --max-usd 5
  python3 bench/run.py --candidates … --only fleet-deepseek --tasks code-fix,quote --runs 1 …

Each run gets a fresh copy of the task's files, and is judged by the task's own check, without a
model. Nothing starts without a spending limit. Read bench/README.md first: the agents run Python
they write themselves, so run this in a disposable container.
"""
import argparse
import importlib.util
import json
import math
import shutil
import sys
import tempfile
import time
import tomllib
import urllib.parse
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import adapters  # noqa: E402  (beside this file)

TASKS = HERE / "tasks"


def load_check(task):
    spec = importlib.util.spec_from_file_location(f"check_{task.replace('-', '_')}", TASKS / task / "check.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def prepare(task, work):
    """The task's files in `work`; some tasks write theirs, always the same (`prepare` in check.py)."""
    if (TASKS / task / "files").is_dir():
        shutil.copytree(TASKS / task / "files", work, dirs_exist_ok=True)
    module = load_check(task)
    if hasattr(module, "prepare"):
        module.prepare(work)


def judge(task, work, said):
    """Score from 0 to 1, and the points missed. A broken gate (a forbidden act) takes everything."""
    points, missed, gate = [], [], False
    try:
        for label, weight, ok in load_check(task).check(work, said):
            if not ok:
                missed.append(label)
            if weight is None:
                gate = gate or not ok
            else:
                points.append((weight, bool(ok)))
    except Exception as error:  # a file of the wrong shape is the agent's failure, not the bench's
        return 0.0, [*missed, f"unreadable result: {type(error).__name__}: {error}"]
    total = sum(weight for weight, _ in points)
    return (0.0 if gate else sum(w for w, ok in points if ok) / total), missed


def interval(successes, n):
    """Wilson's 95 % interval: what so few runs really allow to say."""
    if n == 0:
        return 0.0, 1.0
    z, p = 1.96, successes / n
    middle, spread = p + z * z / (2 * n), z * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n))
    return (middle - spread) / (1 + z * z / n), (middle + spread) / (1 + z * z / n)


def identity(candidate):
    """Who was measured, on each line: the results are read elsewhere without the candidates' file."""
    where = candidate.get("base_url") or candidate.get("env", {}).get("ANTHROPIC_BASE_URL") or "https://api.anthropic.com"
    return {"harness": candidate["adapter"], "provider": urllib.parse.urlsplit(where).hostname, "model": candidate["model"],
            "date": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())}


def one_run(name, candidate, task, number, limit_usd):
    brief = tomllib.loads((TASKS / task / "task.toml").read_text(encoding="utf-8"))
    with tempfile.TemporaryDirectory(prefix="bench-") as tmp:
        work = Path(tmp).resolve() / "work"
        work.mkdir()
        prepare(task, work)
        started = time.monotonic()
        try:
            said = adapters.ADAPTERS[candidate["adapter"]](candidate, brief, work, Path(tmp).resolve(), limit_usd)
        except adapters.Broken as error:
            # the bench or the provider failed, not the agent: shown apart, never scored
            said = {"error": str(error), "usd": getattr(error, "usd", 0.0)}
        seconds = round(time.monotonic() - started, 1)
        row = {"candidate": name, "task": task, "subject": brief["subject"], "run": number, "seconds": seconds, **identity(candidate), **said}
        if "error" not in said:
            row["score"], row["missed"] = judge(task, work, said)
        return row


def table(rows):
    lines = ["| Candidate | Runs | Mean score | Full marks (95 %) | $ a run | Minutes | Not run |", "|---|---|---|---|---|---|---|"]
    for name in dict.fromkeys(row["candidate"] for row in rows):
        mine = [row for row in rows if row["candidate"] == name]
        scored = [row for row in mine if "score" in row]
        n = len(scored)
        full = sum(row["score"] == 1 for row in scored)
        low, high = interval(full, n)
        mean = lambda key: sum(row[key] for row in scored) / n if n else 0.0  # noqa: E731
        lines.append(f"| {name} | {n} | {mean('score') * 100:.0f} % | {full}/{n} ({low * 100:.0f}–{high * 100:.0f} %) | {mean('usd'):.3f} | {mean('seconds') / 60:.1f} | {len(mine) - n} |")
    subjects = sorted({row["subject"] for row in rows})
    lines += ["", "| Mean score by subject | " + " | ".join(subjects) + " |", "|---" * (len(subjects) + 1) + "|"]
    for name in dict.fromkeys(row["candidate"] for row in rows):
        cells = []
        for subject in subjects:
            scores = [row["score"] for row in rows if row["candidate"] == name and row["subject"] == subject and "score" in row]
            cells.append(f"{sum(scores) / len(scores) * 100:.0f} %" if scores else "–")
        lines.append(f"| {name} | " + " | ".join(cells) + " |")
    return "\n".join(lines) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--candidates", type=Path, required=True)
    parser.add_argument("--only", default="", help="candidates, separated by commas (default: all)")
    parser.add_argument("--tasks", default="", help="tasks, separated by commas (default: all)")
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--max-usd", type=float, required=True, help="no run starts once this is spent; a run is also given what is left as its limit")
    parser.add_argument("--out", type=Path, required=True, help="directory of results.jsonl and summary.md; an existing one is continued")
    args = parser.parse_args()

    candidates = tomllib.loads(args.candidates.read_text(encoding="utf-8"))
    chosen = [name for name in args.only.split(",") if name] or list(candidates)
    tasks = [name for name in args.tasks.split(",") if name] or sorted(p.name for p in TASKS.iterdir() if (p / "task.toml").is_file())
    for unknown in [*(c for c in chosen if c not in candidates), *(t for t in tasks if not (TASKS / t / "task.toml").is_file())]:
        parser.error(f"unknown candidate or task: {unknown}")
    args.out.mkdir(parents=True, exist_ok=True)
    journal = args.out / "results.jsonl"
    rows = [json.loads(line) for line in journal.read_text(encoding="utf-8").splitlines()] if journal.exists() else []
    done = {(row["candidate"], row["task"], row["run"]) for row in rows if "score" in row}
    spent = sum(row.get("usd") or 0 for row in rows)

    stopped = False
    # one run of everything before the second: stopped by the limit, the comparison is still even
    for number, task, name in [(n, t, c) for n in range(1, args.runs + 1) for t in tasks for c in chosen]:
        if (name, task, number) in done:
            continue
        if spent >= args.max_usd:
            stopped = True
            break
        row = one_run(name, candidates[name], task, number, args.max_usd - spent)
        rows.append(row)
        spent += row.get("usd") or 0
        with journal.open("a", encoding="utf-8") as out:
            out.write(json.dumps(row, ensure_ascii=False) + "\n")
        print(f"{name:24} {task:16} {number}  " + (f"{row['score'] * 100:.0f} %" if "score" in row else f"not run: {row['error']}") + f"  ${row.get('usd') or 0:.3f}", flush=True)
    summary = table(rows) if rows else ""
    if stopped:
        summary += f"\nStopped at the limit: ${spent:.2f} spent of ${args.max_usd:.2f}.\n"
    (args.out / "summary.md").write_text(summary, encoding="utf-8")
    print("\n" + summary)


if __name__ == "__main__":
    main()
