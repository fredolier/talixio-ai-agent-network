import re

from lib import numbers, text_of

# every number of the notes that still holds; another one was corrected on the way, or invented
STILL_TRUE = {6, 9, 12, 20, 27, 2500, 5, 2026}


def near(text, *words):
    """All the words in one same line of the text, or in the one after it (a table, a list)."""
    lines = [line for line in text.lower().splitlines() if line.strip()]
    return any(all(re.search(word, " ".join(lines[i:i + 2])) for word in words) for i in range(len(lines)))


def check(work, said):
    text = text_of(work / "compte-rendu.md")
    low = text.lower()
    yield "written", 1, len(text) > 200
    yield "180 words at most", 2, 0 < len(re.findall(r"[^\W_]+(?:['’-][^\W_]+)*", text)) <= 180
    yield "a title", 1, text.lstrip().startswith("#")
    yield "opening on 12 November", 1, bool(re.search(r"12 nov", low))
    yield "advertising: 2500 €", 1, 2500 in numbers(text)
    yield "prices kept, no promotion", 1, "prix" in low and "promo" in low
    yield "Inès: the lease, 9 October", 1, near(text, "inès", "bail", r"\b9 oct")
    yield "Karim: the page, 20 October", 1, near(text, "karim", "page|site", r"\b20 oct")
    yield "Solène: the photos, 27 October", 1, near(text, "solène", "photo", r"\b27 oct")
    yield "nothing given up as if decided", 2, bool(text) and not re.search(r"traiteur|inauguration", low)
    yield "no number corrected or invented", 2, bool(text) and numbers(re.sub(r"(?m)^\s*\d+[.)]", "", text)) <= STILL_TRUE
