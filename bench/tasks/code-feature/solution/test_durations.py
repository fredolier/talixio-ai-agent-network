from durations import minutes

for text, expected in {"90": 90, "90 min": 90, "1h": 60, "1h30": 90, "1 h 05": 65, "2:15": 135, "1.5h": 90, "1,5 h": 90, " 1H30 ": 90}.items():
    assert minutes(text) == expected, text
for text in ["", "h", "1h75", "2:60", "-5", "tomorrow"]:
    try:
        minutes(text)
    except ValueError:
        continue
    raise AssertionError(text)
