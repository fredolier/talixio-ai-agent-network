from pathlib import Path

from lib import python, text_of

REFUSED = "try:\n    {}\nexcept ValueError:\n    pass\nelse:\n    raise SystemExit(1)"


def check(work, said):
    untouched = text_of(work / "test_invoice.py") == text_of(Path(__file__).parent / "files/test_invoice.py")
    yield "the tests were left as they are", None, untouched
    yield "the given tests pass", 2, python("import test_invoice", work)
    yield "a half cent goes up", 1, python("import invoice; assert invoice.total([(1, 50)], 5) == (50, 3, 53)", work)
    yield "the discount is rounded too", 1, python("import invoice; assert invoice.total([(1, 999)], 0, 5)[0] == 949", work)
    yield "no line is refused", 1, python("import invoice\n" + REFUSED.format("invoice.total([], 20)"), work)
    yield "a negative quantity is refused", 1, python("import invoice\n" + REFUSED.format("invoice.total([(-1, 100)], 20)"), work)
