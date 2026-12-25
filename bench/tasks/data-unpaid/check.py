import csv
from pathlib import Path

from lib import text_of


def check(work, said):
    rows = list(csv.reader(text_of(work / "unpaid.csv").splitlines()))
    expected = list(csv.reader(text_of(Path(__file__).parent / "solution/unpaid.csv").splitlines()))
    for row in expected[1:]:
        yield f"{row[0]} and its amount", 2, row in rows
    yield "no other invoice", 2, bool(rows) and {row[0] for row in rows[1:] if row} <= {row[0] for row in expected}
    yield "the shape that was asked", 1, rows == expected
