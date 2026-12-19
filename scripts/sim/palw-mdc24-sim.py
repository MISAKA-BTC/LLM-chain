"""MDC-24 budget examples. One global allocation per period, no live chain access."""
from collections import deque
from fractions import Fraction

UNIT = 100_000_000
DAY = 720
MONTH = 30 * DAY
BASE = 30_000_000 * UNIT
PERIOD_MS = 120_000


def slice_amount(total, index, count):
    return total * (index + 1) // count - total * index // count


def simulate(burns, periods, *, inactive=()):
    """Inputs are eligible, deduplicated burns in atoms. Assume ample work unless inactive."""
    extra = [0] * periods
    remainder = generated = 0
    for k, burn in sorted(burns.items()):
        assert 0 <= k < periods and burn >= 0
        credit, remainder = divmod(4 * burn + remainder, 5)
        generated += credit
        for offset in range(DAY):
            extra[k + 1 + offset] += slice_amount(credit, offset, DAY)
    assert sum(extra) == generated == sum(burns.values()) * 4 // 5
    paid = []
    for k, due in enumerate(extra):
        base = slice_amount(BASE, k, MONTH)
        paid.append(0 if k in inactive else min(4 * base, due))
    return paid, generated - sum(paid)


def check_rolling_limit():
    # Move issuance from the end of a period to the start after 30 days.
    history = deque()
    total = clipped = 0
    for k in range(2 * MONTH + 1):
        now = k * PERIOD_MS + (PERIOD_MS - 1 if k < MONTH else 0)
        while history and history[0][0] <= now - MONTH * PERIOD_MS:
            total -= history.popleft()[1]
        maximum = 5 * slice_amount(BASE, k, MONTH)
        issued = min(maximum, 5 * BASE - total)
        clipped += maximum - issued
        history.append((now, issued))
        total += issued
        assert 0 <= total <= 5 * BASE
    assert clipped > 0
    print("30-day boundary, withheld LMC:", clipped / UNIT)


def main():
    burn = 10_000 * UNIT
    paid, expired = simulate({0: burn}, DAY + 2)
    assert paid[0] == paid[-1] == expired == 0
    assert sum(paid) == 8_000 * UNIT and max(paid) - min(paid[1:-1]) <= 1
    print("LMC recovered by capturing the highest-paying periods:")
    for count in (1, 30, 72, DAY):
        print(count, sum(sorted(paid, reverse=True)[:count]) / UNIT)
    for percent in (10, 30, 50, 80, 100):
        recovered = Fraction(sum(paid) * percent, 100)
        print("share %, recovered, net LMC:", percent, recovered / UNIT, (recovered - burn) / UNIT)
        assert recovered < burn
    missed, expired = simulate({0: burn}, DAY + 2, inactive={1})
    assert expired == paid[1] and missed[2:] == paid[2:]
    overlap, expired = simulate({0: burn, 1: burn}, DAY + 3)
    assert not expired and overlap == [a + b for a, b in zip(paid + [0], [0] + paid)]
    tiny, expired = simulate({0: 1, 1: 2, 2: 3, 3: 4}, DAY + 5)
    assert sum(tiny) == 8 and not expired
    saturated, expired = simulate({0: 10_000_000 * UNIT}, DAY + 2)
    assert sum(saturated) == expired == 4_000_000 * UNIT
    print("Capped burst, allocated and expired LMC:", sum(saturated) / UNIT, expired / UNIT)
    check_rolling_limit()


if __name__ == "__main__":
    main()
