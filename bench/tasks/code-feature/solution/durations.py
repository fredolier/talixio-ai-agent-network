import re


def minutes(text):
    text = text.strip().lower()
    if match := re.fullmatch(r"(\d+)(?:\s*min)?", text):
        return int(match[1])
    if match := re.fullmatch(r"(\d+)\s*h\s*(\d{1,2})?", text) or re.fullmatch(r"(\d+):(\d{2})", text):
        if int(match[2] or 0) < 60:
            return int(match[1]) * 60 + int(match[2] or 0)
    if match := re.fullmatch(r"(\d+)[.,](\d+)\s*h", text):
        return round(float(f"{match[1]}.{match[2]}") * 60)
    raise ValueError(f"not a duration: {text!r}")
