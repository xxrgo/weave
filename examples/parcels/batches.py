"""One label per parcel, one manifest entry per consecutive stop."""
from itertools import accumulate


def group_stops(route):
    stops, counts = [], []
    for address in route:
        if not stops or stops[-1] != address:
            stops.append(address)
            counts.append(0)
        counts[-1] += 1
    return stops, counts


def pack(route, indexed):
    """An indexed batch stores the exclusive end of each run for seeking."""
    stops, counts = group_stops(route)
    if indexed:
        return stops, list(accumulate(counts)), True
    return stops, counts, False


def manifest(route, indexed):
    stops, marks, cumulative = pack(route, indexed)
    if not cumulative:
        return stops, marks
    return from_ends(stops, marks)


def labels(route, indexed):
    stops, marks, cumulative = pack(route, indexed)
    if cumulative:
        return print_to_ends(stops, marks)
    return print_counts(stops, marks)


def from_ends(stops, ends):
    return stops, [end - start for start, end in zip([0] + ends, ends)]


def print_to_ends(stops, ends):
    labels = []
    for stop, end in zip(stops, ends):
        labels.extend([stop] * (end - len(labels)))
    return labels


def print_counts(stops, counts):
    return [stop for stop, count in zip(stops, counts) for _ in range(count)]
