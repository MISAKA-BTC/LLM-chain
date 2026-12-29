"""MDC-24 budget examples. One global allocation per period, no live chain access."""
from collections import deque
from fractions import Fraction

UNIT = 100_000_000
DAY = 720
MONTH = 30 * DAY
BASE = 30_000_000 * UNIT
PERIOD_MS = 120_000
WINDOW_TICKS = 7 * DAY
WINDOW_MS = WINDOW_TICKS * PERIOD_MS
WINDOW_CAP = 5 * BASE * WINDOW_TICKS // MONTH


def slice_amount(total, index, count):
    return total * (index + 1) // count - total * index // count


def simulate(burns, periods, *, inactive=()):
    """Inputs are eligible, deduplicated burns in atoms. Assume ample work unless inactive."""
    extra = [0] * periods
    remainder = generated = 0
    for k, burn in sorted(burns.items()):
        assert 0 <= k and k + DAY < periods and burn >= 0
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
    # A rolling week can span parts of 5,041 ticks. Keep the base rate unchanged.
    assert WINDOW_MS == 604_800_000 and WINDOW_CAP == 35_000_000 * UNIT
    assert sum(slice_amount(BASE, k, MONTH) for k in range(WINDOW_TICKS)) == 7_000_000 * UNIT
    history = deque()
    total = clipped = 0
    for k in range(2 * MONTH + 1):
        now = k * PERIOD_MS + (PERIOD_MS - 1 if k < WINDOW_TICKS else 0)
        while history and history[0][0] <= now - WINDOW_MS:
            total -= history.popleft()[1]
        maximum = 5 * slice_amount(BASE, k, MONTH)
        issued = min(maximum, WINDOW_CAP - total)
        clipped += maximum - issued
        history.append((now, issued))
        total += issued
        assert 0 <= total <= WINDOW_CAP
    assert clipped > 0
    print("7-day boundary, withheld LMC:", clipped / UNIT)


def market_roundtrip(gross, market_budgets, creator, *, initial_cash=0, miner_percent=0):
    """Single-model RFC-0016 §4-6. Synthetic opening pool, no other user trades."""
    inventory = 500_000 * UNIT
    virtual = 10_000_000 * UNIT
    buy_burn = gross // 20
    buy_fee = gross // 100 if creator else 0
    deposit = gross - buy_burn - buy_fee
    cash = initial_cash + deposit
    bought = deposit * inventory // (virtual + cash)
    inventory -= bought
    miner = 0
    for lp, purchase in market_budgets:
        filled = purchase * inventory // (virtual + cash + purchase)
        released = filled - filled * lp // purchase
        inventory -= released
        miner += released
        cash += purchase + lp
    assert inventory + miner + bought == 500_000 * UNIT
    liquidated = bought + miner * miner_percent // 100
    sold = (virtual + cash) * liquidated // (inventory + liquidated)
    assert 0 < sold <= cash
    sell_fee = sold // 100 if creator else 0
    net = sold - sold // 20 - sell_fee
    burns = buy_burn + sold // 20
    return net - gross, buy_fee + sell_fee, burns


# RFC-0016 coupled allocation for the first canonical ID at equal weights.
def legs(c, n):
    lp = c // 5
    extra = c - 2 * (c // 20) - 4 * lp
    first_lp = (lp + n - 1) // n
    return first_lp, 3 * first_lp + (extra + n - 1) // n


def holding_path(capital, creator, related, markets, days, saturated, churn, miner_percent=0):
    """Same initial capital plus idle cash. Optional extra round trip before entry."""
    cash_delta = reserve = extra_burn = 0
    if churn:
        pnl, fees, extra_burn = market_roundtrip(churn, [], creator)
        reserve = -pnl - fees - extra_burn
        assert reserve >= 0
        cash_delta = pnl + (fees if related else 0)
    # Both entry purchases mature at period 0. Exit burn matures after liquidation.
    credit = (capital // 20 + extra_burn) * 4 // 5
    budgets = []
    for k in range(days * DAY):
        base = slice_amount(BASE, k + 1, MONTH)
        extra = slice_amount(credit, k, DAY) if k < DAY else 0
        total = 5 * base if saturated else base + min(4 * base, extra)
        budgets.append(legs(total, markets))
    pnl, fees, _ = market_roundtrip(capital, budgets, creator, initial_cash=reserve,
                                   miner_percent=miner_percent)
    return cash_delta + pnl + (fees if related else 0)


def paired_stress(miner_percent):
    deltas = []
    both_positive = 0
    for days in (1, 3, 7):
        for markets in (1, 7):
            for saturated in (False, True):
                for capital in (1_000, 10_000, 100_000, 1_000_000):
                    for creator, related in ((False, False), (True, False), (True, True)):
                        args = (capital * UNIT, creator, related, markets, days, saturated)
                        normal = holding_path(*args, churn=0, miner_percent=miner_percent)
                        manipulated = holding_path(*args, churn=100_000 * UNIT, miner_percent=miner_percent)
                        deltas.append(manipulated - normal)
                        both_positive += min(normal, manipulated) > 0
                        if args == (100_000 * UNIT, False, False, 7, 7, True):
                            print("Same positive holding, normal / churn / delta:",
                                  normal / UNIT, manipulated / UNIT, deltas[-1] / UNIT)
    print("Miner share %:", miner_percent)
    print("Paired cases, both positive, positive delta, min/max delta:", len(deltas),
          both_positive, sum(x > 0 for x in deltas), min(deltas) / UNIT, max(deltas) / UNIT)
    assert len(deltas) == 144 and both_positive and max(deltas) < 0


def supply_examples():
    # Steady state after warm-up, including carry-in from previous periods.
    for millions in (0, 5, 10, 25, 35, 50, 100):
        burn = millions * 1_000_000 * UNIT
        issued = min(WINDOW_CAP, BASE * WINDOW_TICKS // MONTH + 4 * burn // 5)
        print("7-day burn, issuance, net (M LMC):", millions, issued / (UNIT * 1_000_000),
              (issued - burn) / (UNIT * 1_000_000))


def market_stress():
    # Registered creator either unrelated or fully controlled by the trader.
    for days in (1, 3, 7):
        for markets in (1, 7):
            base = [slice_amount(BASE, k, MONTH) for k in range(days * DAY)]
            limit = 10_000_000 * UNIT * 2 * markets // (100 * DAY)
            variants = {"base": base, "full": [5 * q for q in base],
                        "limited": [max(q, min(5 * q, limit)) for q in base]}
            for variant, budgets in variants.items():
                budgets = [legs(c, markets) for c in budgets]
                gains = []
                for capital in (1_000, 10_000, 100_000, 1_000_000):
                    for creator in (False, True):
                        pnl, fees, burned = market_roundtrip(capital * UNIT, budgets, creator)
                        for returned in ({0, fees} if creator else {0}):
                            trading = pnl + returned
                            # Stress upper bound, not a second issuance in the simulated path.
                            gains.append((trading, trading + 4 * burned // 5))
                if days == 3 and markets == 7:
                    assert all((x > 0) == (variant == "full") for x, _ in gains)
                if days == 7 and variant == "limited":
                    assert max(x for x, _ in gains) > 0
                print("AMM days, markets, variant, positive trades, best P&L, best with rebate bound:",
                      days, markets, variant, sum(x > 0 for x, _ in gains),
                      max(x for x, _ in gains) / UNIT, max(y for _, y in gains) / UNIT)


def timing_stress():
    # Shares are LMC-equivalent values of eligible work, not wallet counts.
    for burn in (10_000, 5_000_000):
        normal, _ = simulate({0: burn * UNIT}, 2 * DAY + 2)
        prize = max(normal)
        for delay in (1, 30, 360):
            delayed, _ = simulate({delay: burn * UNIT}, len(normal))
            # A late proof of already protected maturity cannot reset its clock.
            anchored = [amount if k > delay else 0 for k, amount in enumerate(normal)]
            def proceeds(path):
                return sum(amount * (1 if k <= DAY else 8) for k, amount in enumerate(path))
            shifted = Fraction(proceeds(delayed) - proceeds(normal), 10 * UNIT) - delay
            fixed = Fraction(proceeds(anchored) - proceeds(normal), 10 * UNIT) - delay
            assert fixed < 0
            print("Delay burn, periods, shifted net, anchored net:", burn, delay, float(shifted), float(fixed))
        for share in (10, 30, 50, 80):
            for excluded in (25, 50, 100):
                others = 100 - share
                eligible = share + Fraction(others * (100 - excluded), 100)
                baseline = Fraction(prize * share, 100)
                redistributed = prize * share / eligible
                frozen = Fraction(prize * share, share + others)
                assert frozen == baseline < redistributed
                if share == 30 and excluded == 50:
                    print("Exclusion burn, variable vs fixed gain:",
                          burn, float((redistributed - baseline) / UNIT), float((frozen - baseline) / UNIT))
        for probability in (1, 10, 50):
            for cost in (1, 10, 100):
                # Compare the same success and cost under different exposed shares.
                for exposed in (1, 2, 10, 50, 100):
                    gain = Fraction(prize * probability * exposed, 10_000 * UNIT) - cost
                    if burn == 5_000_000 and probability == cost == 10:
                        print("Reorg replaceable %, net:", exposed, float(gain))
                # Conditional on a different work item being able to replace the old one.
                old_owner = "incumbent"
                new_owner = "challenger"
                for protected in (False, True):
                    beneficiary = old_owner if protected else new_owner
                    captured = prize if beneficiary == new_owner else 0
                    expected = Fraction(captured * probability, 100 * UNIT) - cost
                    if protected:
                        assert expected == -cost
                    if probability == 10 and cost == 10:
                        print("Reorg burn, fixed owner, expected net:", burn, protected, float(expected))


def spot_stress():
    # A hypothetical external contract settles on a temporary reserve ratio.
    initial = 10_000_000 * UNIT
    for amount in (10_000, 100_000, 1_000_000):
        gross = amount * UNIT
        net = gross - gross // 20
        inventory = 500_000 * UNIT
        tokens = net * inventory // (initial + net)
        move = Fraction((initial + net) * inventory, initial * (inventory - tokens)) - 1
        pnl, _, burns = market_roundtrip(gross, [], False)
        assert pnl + 4 * burns // 5 < 0
        for notional in (0, 500_000, 600_000):
            # Both portfolios have the same exposure. Flat unmanipulated reference.
            difference = pnl + notional * UNIT * move
            print("Spot trade, external notional, delta:", amount, notional, float(difference / UNIT))
        print("Spot gross, move %, cash P&L, external break-even notional:",
              amount, float(100 * move), pnl / UNIT, float(-pnl / move / UNIT))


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
    timing_stress()
    spot_stress()
    market_stress()
    for miner_percent in (0, 30, 100):
        paired_stress(miner_percent)
    supply_examples()


if __name__ == "__main__":
    main()
