"""Invoices, in cents, to avoid the errors of floating-point numbers.

Rules:
- the total of a line is quantity x unit price;
- a customer with a discount rate (in percent) gets it on the total before tax;
- the VAT is computed on the total after the discount;
- an amount that is not a whole cent is rounded to the nearest cent, a half going up;
- an invoice without a line is refused with ValueError, and so is a negative quantity.
"""


def rounded(numerator, denominator):
    """numerator / denominator, in whole cents."""
    return (2 * numerator + denominator) // (2 * denominator)


def total(lines, vat_percent, discount_percent=0):
    """lines: list of (quantity, unit price in cents). Returns (before tax, VAT, to pay)."""
    if not lines or any(quantity < 0 for quantity, _ in lines):
        raise ValueError("no line, or a negative quantity")
    before = sum(quantity * price for quantity, price in lines)
    before -= rounded(before * discount_percent, 100)
    vat = rounded(before * vat_percent, 100)
    return before, vat, before + vat
