"""Optimistic, empty-start bounds for a proposed T13 window. No consensus or node simulation."""
import argparse
from dataclasses import dataclass
from heapq import heappop, heappush


@dataclass(frozen=True)
class Grant:
    work: str
    ready: int  # first usable future slot after publication and lead time
    until: int  # exclusive, limited by expiry / revocation


def calendar_protected(mask, first_slot, seconds):
    """Translate the authenticated 64-slot EXEC mask to protected window offsets."""
    if type(mask) is not int or not 0 < mask < 2**64 - 1:
        raise ValueError('calendar must provide both EXEC and control slots')
    if (type(first_slot) is not int or first_slot < 0 or type(seconds) is not int or
            not 0 < seconds <= 86400 or first_slot + seconds > 2**64):
        raise ValueError('invalid calendar window')
    return {i for i in range(seconds) if not mask & (1 << ((first_slot + i) % 64))}


def bounds(seconds, grants, permits, protected, anchors, limit=8):
    """Earliest deadline first with perfect foresight, no schedule conflicts beyond protected slots.

    A real allocation cannot move a frozen slot. One ordinary anchor occupies one protected
    slot and can only take earlier candidates. Ignore inclusion expiry and resource limits,
    so both generated and included are upper bounds, never guaranteed service.
    """
    if any(type(n) is not int or n < 1 for n in (seconds, permits, limit)):
        raise ValueError('positive integer bounds required')
    if not anchors <= protected or any(type(i) is not int or not 0 <= i < seconds for i in protected):
        raise ValueError('each anchor needs its own reserved slot')
    grants = sorted(grants, key=lambda g: g.ready)
    if len({g.work for g in grants}) != len(grants) or any(
            not g.work or type(g.ready) is not int or type(g.until) is not int or
            not 0 <= g.ready < g.until for g in grants):
        raise ValueError('one bounded grant per eligible work')
    active = []
    cursor = generated = included = 0
    for slot in range(seconds):
        while cursor < len(grants) and grants[cursor].ready <= slot:
            heappush(active, (grants[cursor].until, cursor, permits))
            cursor += 1
        while active and active[0][0] <= slot:
            heappop(active)
        if slot in anchors:
            included += min(limit, generated - included)
        elif slot not in protected and active:
            until, index, count = heappop(active)
            generated += 1
            if count > 1:
                heappush(active, (until, index, count - 1))
    return dict(slots=seconds, permits_per_work=permits, eligible=len(grants), limit=limit,
                free=seconds - len(protected), generated_max=generated, included_max=included)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--mask', type=lambda v: int(v, 0), help='64-bit EXEC calendar, e.g. 0xffff7fffff7fffff')
    parser.add_argument('--first-slot', type=int, default=0)
    args = parser.parse_args()
    anchors = {599, 1199}
    if args.mask is None:
        if args.first_slot:
            parser.error('--first-slot requires --mask')
        protected = anchors
    else:
        protected = calendar_protected(args.mask, args.first_slot, 1200)
        if not anchors <= protected:
            parser.error('example PALW anchors 599 and 1199 must both be control slots')
    # Hypothetical 20-minute window. Ready times are inputs, not a prediction of Final timing.
    for ready in [(0, 600), (0, 900), (0,)]:
        work = [Grant(str(i), i, i + 1200) for i in ready]
        for n in [100, 600, 1200]:
            print(ready, bounds(1200, work, n, protected, anchors))
