"""Hidden runtime tests. Never copy this folder into an agent's repo."""

import random

BANNED = [r"binary_search", r"partition_point"]


def _case(name, items, keys):
    present = set(items)

    def check(output):
        lines = output.split("\n")
        if lines.pop() != "" or len(lines) != len(keys):
            return f"expected {len(keys)} lines, got {len(lines)}"
        for key, line in zip(keys, lines):
            if line == "none":
                right = key not in present
            else:
                right = line.isdecimal() and int(line) < len(items) and items[int(line)] == key
            if not right:
                return f"key {key}: got {line[:40]!r}"
        return None

    return name, " ".join(map(str, items)) + "\n" + " ".join(map(str, keys)) + "\n", check


def cases():
    top = 2**32 - 1
    rng = random.Random(20261222)
    yield _case("empty", [], [0, 1, top])
    yield _case("single", [5], [4, 5, 6])
    yield _case("two", [1, 3], [0, 1, 2, 3, 4])
    yield _case("extremes", [0, 1, top - 1, top], [0, 1, 2, top - 2, top - 1, top])
    yield _case("duplicates", [2, 2, 2, 4, 4, 9], [1, 2, 3, 4, 5, 9, 10])
    for size in range(1, 40):
        items = sorted(rng.randrange(60) for _ in range(size))
        yield _case(f"random-{size}", items, list(range(61)))
    # A linear scan needs around 10^11 steps here.
    yield _case("large", list(range(0, 2_000_000, 2)), [rng.randrange(1_000_000) * 2 + 1 for _ in range(200_000)])
