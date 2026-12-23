"""Hidden runtime tests. Never copy this folder into an agent's repo."""

import random

BANNED = []


def _parse(text):
    """Our own reading of the format, or None for an error."""
    if text and not text.endswith("\n"):
        return None
    pairs = [line.partition("=") for line in text.split("\n")[:-1]]
    return pairs if all(key and equals for key, equals, _ in pairs) else None


def _case(name, text):
    pairs = _parse(text)
    show = lambda part: "".join(f"{byte} " for byte in part.encode())
    right = "error\n" if pairs is None else "".join(f"{show(key)}= {show(value)}\n" for key, _, value in pairs)

    def check(output):
        if output == right:
            return None
        for index, pair in enumerate(zip(output.split("\n"), right.split("\n"))):
            if pair[0] != pair[1]:
                return f"line {index}: expected {pair[1][:40]!r}, got {pair[0][:40]!r}"
        return "wrong number of lines"

    return name, text, check


def cases():
    rng = random.Random(20261223)
    yield _case("empty", "")
    yield _case("one", "key=value\n")
    yield _case("two", "a=1\nb=2\n")
    yield _case("no-value", "a=\n")
    yield _case("equals-in-value", "a=b=c\nd==\n")
    yield _case("same-key", "a=1\na=2\n")
    yield _case("odd-bytes", "\u00e9\t =\r \u20ac\0\n")
    yield _case("not-ended", "a=1")
    yield _case("last-not-ended", "a=1\nb=2")
    yield _case("only-key", "a\n")
    yield _case("only-key-at-the-end", "a=1\nb")
    yield _case("no-key", "=1\n")
    yield _case("no-key-later", "a=1\n=\n")
    yield _case("blank-line", "\n")
    yield _case("blank-line-later", "a=1\n\n")
    for index in range(60):
        yield _case(f"random-{index}", "".join(rng.choice("ab==\n\n") for _ in range(rng.randrange(1, 9))))
    for index in range(20):
        lines = ("k" * rng.randrange(1, 5) + "=" + "v=" * rng.randrange(4) for _ in range(rng.randrange(1, 9)))
        yield _case(f"valid-{index}", "\n".join(lines) + "\n")
    # Copying what was read so far for each byte needs around 10^12 steps here.
    yield _case("large", "k" * 1_000_000 + "=" + "v" * 1_500_000 + "\n" + "a=1\n" * 100_000)
