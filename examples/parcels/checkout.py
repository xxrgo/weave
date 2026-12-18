"""A quote is public, while a priority booking requires a verified account."""

from rates import carrier_rate


def estimate_shipping(grams):
    return carrier_rate(grams, False)


def book_shipping(grams, verified):
    if not verified:
        raise PermissionError("ACCOUNT_REQUIRED")
    return carrier_rate(grams, True)
