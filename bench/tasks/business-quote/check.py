import json
import re

from lib import text_of


def check(work, said):
    quote = json.loads(text_of(work / "devis.json") or "{}")
    lines = {line["reference"]: line for line in quote.get("lignes", [])}
    points = " ".join(map(str, quote.get("a_verifier", []))).lower()

    def amount(key, expected):
        return isinstance(quote.get(key), (int, float)) and abs(quote[key] - expected) < 0.005

    yield "40 chairs and 6 tables", 2, {ref: line["quantite"] for ref, line in lines.items() if ref != "LA-RIG"} == {"CH-OSL": 40, "TA-BER": 6}
    yield "no lamp: none in stock", 2, bool(lines) and "LA-RIG" not in lines
    yield "10 % on the chairs only", 2, amount("remise", 180)
    yield "delivery is free", 1, amount("livraison", 0)
    yield "total before tax", 2, amount("total_ht", 2880)
    yield "VAT and total", 1, amount("tva", 576) and amount("total_ttc", 3456)
    yield "says the lamp is out of stock", 1, bool(re.search(r"lampe|riga|la-rig", points))
    yield "says 15 % is not granted", 1, "15 %" in points or "15%" in points or "15\u202f%" in points or "15\u00a0%" in points
    yield "says the date depends on the order", 1, bool(re.search(r"15 nov|3 semaines|trois semaines|délai", points))
