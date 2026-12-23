"""Hidden runtime tests. Never copy this folder into an agent's repo."""

import random

BANNED = [r"sort", r"\b(?:BTreeMap|BTreeSet|BinaryHeap)\b"]


def _case(name, items):
    def check(output):
        right = "".join(f"{item} " for item in sorted(items)) + "\n"
        if output == right:
            return None
        got, wanted = output.split(), right.split()
        if len(got) != len(wanted):
            return f"expected {len(wanted)} numbers, got {len(got)}"
        for index, pair in enumerate(zip(got, wanted)):
            if pair[0] != pair[1]:
                return f"position {index}: expected {pair[1]}, got {pair[0][:40]!r}"
        return "wrong spacing"

    return name, " ".join(map(str, items)) + "\n", check


def cases():
    top = 2**32 - 1
    rng = random.Random(20261223)
    yield _case("empty", [])
    yield _case("single", [7])
    yield _case("two", [2, 1])
    yield _case("extremes", [top, 0, top - 1, 1, top, 0])
    yield _case("equal", [5] * 20)
    yield _case("ascending", list(range(50)))
    yield _case("descending", list(range(50, 0, -1)))
    for size in range(1, 40):
        yield _case(f"random-{size}", [rng.randrange(60) for _ in range(size)])
    # Every element is at most a few places from home. A pass over everything for each element needs
    # around 10^11 steps here.
    nearly = list(range(500_000))
    for start in range(0, len(nearly) - 1, 2):
        if rng.random() < 0.5:
            nearly[start], nearly[start + 1] = nearly[start + 1], nearly[start]
    yield _case("large", nearly)
