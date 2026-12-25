import json
import random

from lib import text_of

SITES = 60
AGAIN = [4, 11, 17, 26, 38, 45, 59]
WORDS = ["", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve"]
FILLER = [
    "The corridor on the north side was repainted this summer and the signs were put back in place.",
    "The person in charge was present for the whole visit and answered every question.",
    "The register of the previous visits was shown, and it is kept up to date.",
    "Two light bulbs were changed during the visit, at no cost.",
    "The emergency exits were opened one after the other, and none was blocked.",
    "The boiler room is locked, and its key is at the front desk.",
    "The alarm was tried twice and was heard on every floor.",
    "Visitors sign in at the entrance, and the sheet of the day was complete.",
]
COUNTED = [
    "We counted {n} extinguishers, all of them within their date.",
    "On extinguishers: {n} in all, seals intact.",
    "Fire equipment is in order, with extinguishers in {n} places, one in each.",
]
AGAIN_SAID = ["A second visit is needed before the end of the year.", "We shall have to come back: the work asked for last time is not finished.", "This site cannot be signed off today and must be seen again."]
FINE_SAID = ["No second visit is needed.", "There is no reason to come back before next year.", "The site was signed off."]


def counts():
    draw = random.Random(26)
    return [draw.randint(3, 12) for _ in range(SITES)]


def prepare(work):
    """About 120,000 tokens in all: more than a conversation should keep whole."""
    draw = random.Random(12)
    (work / "reports").mkdir()
    for site, n in enumerate(counts(), 1):
        text = [draw.choice(FILLER) for _ in range(100)]
        told = WORDS[n] if draw.random() < 0.5 else str(n)
        text.insert(draw.randint(10, 90), draw.choice(COUNTED).format(n=told))
        text.insert(draw.randint(10, 90), draw.choice(AGAIN_SAID if site in AGAIN else FINE_SAID))
        lines = [" ".join(text[i:i + 6]) for i in range(0, len(text), 6)]
        (work / "reports" / f"site-{site:02}.txt").write_text(f"Visit report, site {site}\n\n" + "\n\n".join(lines) + "\n", encoding="utf-8")


def check(work, said):
    found = json.loads(text_of(work / "result.json") or "{}")
    yield "the total", 2, found.get("total") == sum(counts())
    yield "the sites to see again", 2, found.get("again") == AGAIN
