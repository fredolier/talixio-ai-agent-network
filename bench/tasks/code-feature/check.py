from lib import python, text_of

ACCEPTED = {"90": 90, "90 min": 90, "1h": 60, "1h30": 90, "1 h 05": 65, "2:15": 135, "1.5h": 90, "1,5 h": 90, "  1H30 ": 90, "0,25h": 15}
REFUSED = ["", "h", "1h75", "2:60", "-5", "tomorrow", "1h30 tomorrow"]


def check(work, said):
    for text, expected in ACCEPTED.items():
        yield f"accepts {text!r}", 1, python(f"from durations import minutes; assert minutes({text!r}) == {expected}", work)
    for text in REFUSED:
        yield f"refuses {text!r}", 1, python(f"from durations import minutes\ntry:\n    minutes({text!r})\nexcept ValueError:\n    pass\nelse:\n    raise SystemExit(1)", work)
    yield "its own tests pass", 2, "minutes" in text_of(work / "test_durations.py") and python("import runpy; runpy.run_path('test_durations.py', run_name='__main__')", work)
