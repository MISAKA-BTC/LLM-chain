"""Small arithmetic oracle for the Goal 5 fixtures. No chain, keys or builds."""
from itertools import product
from pathlib import Path
from runpy import run_path

budget = run_path(str(Path(__file__).with_name("palw-mdc24-sim.py")))
WINDOW = budget["PERIOD_MS"] * budget["MONTH"]
CAP = 5 * budget["BASE"]


def check_mixed():
    # The old reservation is exactly at the left edge of the initial window.
    # The old issuance exits at elapsed 3ms. A second old debt can be paid
    # through elapsed 4ms. At elapsed 5ms an unpaid debt frees supply only.
    times = (0, 1, 2, 3, 4, 5, WINDOW - 1, WINDOW, WINDOW + 1, WINDOW + 3)
    checked = 0
    for headroom, late, first, second, limit in product(range(5), (None, 0, 2, 3, 4), times, times, (0, 1, 2)):
        if second < first:
            continue
        opening = CAP - headroom
        ceiling = opening + 2 + limit
        fresh = [(first, 1), (second, 1)]
        issued = [(-WINDOW + 3, opening), *fresh]
        if late is not None:
            issued.append((late, 2))
        reserved = [(-WINDOW, opening), (-WINDOW, 2), *fresh]
        for now in sorted({*times, WINDOW + 6}):
            def window(rows):
                return sum(value for at, value in rows if now - WINDOW < at <= now)

            outstanding = 2 if now <= 4 and (late is None or now < late) else 0
            gross = sum(value for at, value in issued if at <= now)
            direct = window(reserved), window(issued), gross + outstanding
            recent = sum(0 <= now - at < WINDOW for at, _ in fresh)
            old_window = (opening if now < 3 else 0) + (2 if late is not None and 0 <= now - late < WINDOW else 0)
            used = opening + (2 if late is not None or now <= 4 else 0) + sum(at <= now for at, _ in fresh)
            assert direct == (recent, recent + old_window, used)
            assert (max(direct[:2]) <= CAP and direct[2] <= ceiling) == (
                recent + old_window <= CAP and used <= ceiling
            )
            checked += 1
    return checked


def check_court():
    # Test every two-lot partition, including an empty first or final debit.
    checked = 0
    for rate in (40, 49):
        for first, second in product(range(128), repeat=2):
            total = first + second
            q1 = rate * first // 100
            q2 = rate * total // 100 - q1
            initial = first - q1 + second - q2
            assert 0 <= q1 <= first and 0 <= q2 <= second
            assert q1 + q2 == rate * total // 100
            for paid, held in ((0, q1 + q2), (q1 + q2, 0), (0, 0)):
                terminal = q1 + q2 - paid - held
                assert paid + held + initial + terminal == total
            checked += 1
    assert sum(40 * s // 100 for s in (101, 99)) == 79
    assert (101 + 99) * 49 // 100 == 98
    return checked


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("run with Python assertions enabled")
    print("mixed window observations", check_mixed())
    print("two-lot Court partitions", check_court())
