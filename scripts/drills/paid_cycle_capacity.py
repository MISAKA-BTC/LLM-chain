"""Conditional steady-arrival capacity bounds for one model and contract.

A resource is specific to one host, payer, worker group or calendar window.
A null limit or cost means unmeasured. Pooling across these scopes is up to the
caller only when the signed contract actually permits it.
"""
import argparse
import json
from pathlib import Path


def natural(value, name, *, optional=False):
    if value is None and optional:
        return None
    if type(value) is not int or value < 0:
        raise ValueError(f'{name} must be a nonnegative integer')
    return value


def outstanding(lifetime, horizon, period):
    if lifetime is None:
        return horizon
    # Release is exclusive at the contractual boundary. A pin remaining
    # after that boundary must be entered separately with its own lifetime.
    if lifetime == 0:
        return 0
    return min(horizon, (lifetime + period - 1) // period)



def stock_bound(prior, carried, additions, capacity, cycles, period):
    # Cycle 0 is the pre-run snapshot. The first inflow is at t=0 and
    # cycle n samples after arrivals at t=(n-1)*period. An obligation that
    # reaches its exclusive release boundary at a sample frees room first.
    def held(cycle, *, include_unresolved=True):
        elapsed = max(0, cycle - 1) * period
        carry = sum(amount for amount, remaining in carried
                    if (remaining is None and include_unresolved)
                    or (remaining is not None and elapsed < remaining))
        new = sum(amount * outstanding(lifetime, cycle, period) for amount, lifetime in additions
                  if include_unresolved or lifetime is not None)
        return prior + carry + new

    # Arrivals are monotone between carried releases. Only search the start
    # and interval ends, so long observation horizons need no per-cycle scan.
    segment_ends = sorted({0, cycles, *(outstanding(remaining, cycles, period) for _, remaining in carried)})
    peak_cycle, peak = max(((cycle, held(cycle)) for cycle in segment_ends), key=lambda entry: (entry[1], -entry[0]))
    if capacity is None or peak <= capacity:
        return peak, held(cycles), peak_cycle, None, False

    first, first_over = 0, None
    for end in segment_ends:
        if held(end) > capacity:
            low, high = first, end
            while low < high:
                middle = (low + high) // 2
                if held(middle) > capacity:
                    high = middle
                else:
                    low = middle + 1
            first_over = low
            break
        first = end + 1
    known_peak = max(held(cycle, include_unresolved=False) for cycle in segment_ends)
    return peak, held(cycles), peak_cycle, first_over, known_peak <= capacity

def resource_bound(spec, rates, cycles, period):
    kind = spec['kind']
    if kind not in ('stock', 'service'):
        raise ValueError('expected stock or service')
    capacity = natural(spec['capacity'], 'capacity', optional=True)
    prior = natural(spec['prior'], 'prior')
    per_cycle = 0
    additions = []
    unresolved = False
    unknown = []
    for item in spec['obligations']:
        arrivals = rates[item['arrival']]
        if not arrivals:
            continue
        lifetime = natural(item['holdSeconds'], 'holdSeconds', optional=True) if kind == 'stock' else None
        cost = natural(item['amount'], 'amount', optional=True)
        if cost is None:
            unknown.append(item['arrival'])
            unresolved |= kind == 'stock' and lifetime is None
            continue
        new = arrivals * cost
        per_cycle += new
        if kind == 'stock':
            unresolved |= lifetime is None and new > 0
            additions.append((new, lifetime))
    first_over = peak_stock_cycle = end_stock = prior_at_checkpoint = None
    depends_on_tail = False
    if kind == 'service':
        if spec.get('priorObligations'):
            raise ValueError('priorObligations are allowed only for stock')
        # Backlog is measured immediately before/after service in the last
        # cycle. Report the peak also when an initial backlog drains.
        if capacity is None:
            peak = after = None
        else:
            growth = per_cycle - capacity
            last_before = max(0, prior + (cycles - 1) * growth) + per_cycle
            peak = max(prior + per_cycle, last_before)
            after = max(0, prior + cycles * growth)
        exceeds = capacity is not None and per_cycle > capacity
    else:
        # `prior` remains the persistent baseline for older inputs. Enter a
        # distinct observed custody cohort here only if it is outside that
        # baseline; award buckets and the native UTXO must not be summed twice.
        carried = []
        for item in spec.get('priorObligations', []):
            remaining = natural(item['remainingHoldSeconds'], 'remainingHoldSeconds', optional=True)
            if remaining == 0:
                continue
            amount = natural(item['amount'], 'carried amount', optional=True)
            if amount is None:
                unknown.append('carried')
                unresolved |= remaining is None
            else:
                unresolved |= remaining is None and amount > 0
                carried.append((amount, remaining))
        prior_at_checkpoint = prior + sum(amount for amount, _ in carried)
        peak, end_stock, peak_stock_cycle, first_over, depends_on_tail = stock_bound(
            prior, carried, additions, capacity, cycles, period,
        )
        after = None
        exceeds = first_over is not None
    status = ('exceeds-if-tail-persists' if exceeds and depends_on_tail else 'exceeds' if exceeds
              else 'unknown' if unknown or capacity is None or unresolved
              else 'within-aggregate-bound')
    return dict(resource=spec['resource'], unit=spec['unit'], kind=kind, scope=spec['scope'],
                basis=spec['basis'], status=status, capacity=capacity, addedPerCycleLowerBound=per_cycle,
                peakUnderScenario=peak, endServiceBacklogUnderScenario=after, unknownCosts=unknown,
                unresolvedTail=unresolved, firstStockExcessCycleUnderScenario=first_over,
                priorStockAtCheckpointLowerBound=prior_at_checkpoint,
                endStockUnderScenario=end_stock, peakStockCycleUnderScenario=peak_stock_cycle)


def analyze(data):
    period = natural(data['cycleSeconds'], 'cycleSeconds')
    if not period or not data['resources'] or not data['scenarios']:
        raise ValueError('expected a positive period, resources and scenarios')
    results = []
    for scenario in data['scenarios']:
        rates = {k: natural(v, k) for k, v in scenario['arrivalsPerCycle'].items()}
        cycles = natural(scenario['cycles'], 'cycles')
        if not cycles:
            raise ValueError('expected positive cycles')
        results.append(dict(scenario=scenario, resources=[
            resource_bound(spec, rates, cycles, period) for spec in data['resources']]))
    return dict(model=data['model'], profile=data['profile'], cycleSeconds=period, scenarios=results,
                qualification='conditional bounds only; verify deadlines and actual resource release on the selected branch')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('input', type=Path)
    args = parser.parse_args()
    print(json.dumps(analyze(json.loads(args.input.read_bytes())), ensure_ascii=False, indent=2))
