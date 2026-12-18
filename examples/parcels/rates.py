"""Toy parcel rates in cents. This example needs only the Python standard library."""


def carrier_rate(grams, priority):
    if grams <= 0:
        raise ValueError("WEIGHT_REQUIRED")
    base = 450 + 75 * ((grams - 1) // 500)
    return base + (250 if priority else 0)
