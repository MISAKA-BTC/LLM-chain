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
    first_over = None
    depends_on_tail = False
    if kind == 'service':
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
        def held(cycle):
            return prior + sum(new * outstanding(lifetime, cycle, period) for new, lifetime in additions)

        peak, after = held(cycles), None
        exceeds = capacity is not None and peak > capacity
        if exceeds:
            released_or_fixed = prior + sum(new * outstanding(lifetime, cycles, period) for new, lifetime in additions if lifetime is not None)
            depends_on_tail = released_or_fixed <= capacity
            # Stock is monotone for steady arrivals and fixed exclusive release times.
            low, high = 0, cycles
            while low < high:
                middle = (low + high) // 2
                if held(middle) > capacity:
                    high = middle
                else:
                    low = middle + 1
            first_over = low
    status = ('exceeds-if-tail-persists' if exceeds and depends_on_tail else 'exceeds' if exceeds
              else 'unknown' if unknown or capacity is None or unresolved
              else 'within-aggregate-bound')
    return dict(resource=spec['resource'], unit=spec['unit'], kind=kind, scope=spec['scope'],
                basis=spec['basis'], status=status, capacity=capacity, addedPerCycleLowerBound=per_cycle,
                peakUnderScenario=peak, endServiceBacklogUnderScenario=after, unknownCosts=unknown,
                unresolvedTail=unresolved, firstStockExcessCycleUnderScenario=first_over)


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
