#!/usr/bin/env python3
"""Audit one uninterrupted T13 realtime producer log. Never infer generation or finality."""
import argparse
from collections import Counter
import json
from pathlib import Path
import re


MAX = (1 << 64) - 1
MARK = 'TX09_EXEC_POLL '
TERMINAL = {'submitted', 'past-clock', 'production-error'}
OUTCOMES = TERMINAL | {'empty-unsigned', 'changed-parent', 'changed-daa', 'view-unavailable',
                       'no-tx-permit', 'other-bond', 'already-used', 'plan-mismatch'}
PROFILE = ('genesisMs', 'originMs', 'execMask', 'lifetime')


def unique(pairs):
    row = dict(pairs)
    if len(row) != len(pairs):
        raise ValueError('duplicate key')
    return row


def uint(n):
    return type(n) is int and 0 <= n <= MAX


def clock(row):
    """Independently replay the diagnostic using global slots, not DAA or poll time."""
    stamp = row['genesisMs'] + 1000 * row['round']
    if not row['originMs'] <= stamp <= MAX:
        return None, 'outside-origin'
    slot = (stamp - row['originMs']) // 1000
    mask = int(row['execMask'], 16)

    def executable(index):
        return mask & (1 << (index % 64))

    if not executable(slot):
        return slot, 'protected'
    if row['rateClockMs'] is None:
        return slot, 'unavailable'
    current = row['rateClockMs'] // 1000
    if current < slot:
        return slot, 'ahead-of-clock'
    if current - slot > row['lifetime']:
        return slot, 'expired'
    if all(executable(i) for i in range(max(0, current - min(63, row['lifetime'])), current + 1)):
        return slot, 'no-control'
    return slot, 'within-clock'


def validate(row):
    if not isinstance(row, dict) or not all(uint(row[k]) for k in
            ('genesisMs', 'originMs', 'round', 'daa', 'ns', 'read', 'lifetime')):
        raise ValueError('expected unsigned counters')
    if not 1 <= row['read'] <= 5 or row['outcome'] not in OUTCOMES:
        raise ValueError('unknown attempt or outcome')
    if not re.fullmatch('[0-9a-f]{128}', row['parent']):
        raise ValueError('invalid selected parent')
    if not re.fullmatch('[0-9a-f]{16}', row['execMask']) or int(row['execMask'], 16) in (0, MAX):
        raise ValueError('invalid schedule')
    if type(row['stable']) is not bool or any(row[k] is not None and not uint(row[k])
                                              for k in ('slot', 'rateClockMs')):
        raise ValueError('invalid observation')
    if not row['stable'] and row['rateClockMs'] is not None:
        raise ValueError('stale clock')
    if clock(row) != (row['slot'], row['clock']):
        raise ValueError('inconsistent rate clock or slot')


def audit(lines):
    prev = None
    counts, clocks = Counter(), Counter()
    rounds = gaps = unstable = after_empty = fresh_view = submissions_after_empty = 0
    for number, line in enumerate(lines, 1):
        if 'TX09_CLOCK_UNAVAILABLE realtime EXEC poll' in line:
            raise ValueError(f'line {number} missing monotonic sample')
        if 'TX09_EXEC_POLL' not in line:
            continue
        try:
            row = json.loads(line.split(MARK, 1)[-1], object_pairs_hook=unique)
            validate(row)
            if prev:
                if any(row[k] != prev[k] for k in PROFILE):
                    raise ValueError('profile changed')
                if row['ns'] < prev['ns'] or row['round'] < prev['round']:
                    raise ValueError('time or round regression')
            if not prev or row['round'] != prev['round']:
                if row['read'] != 1:
                    raise ValueError('missing first attempt')
                if prev:
                    gaps += row['round'] - prev['round'] - 1
                rounds += 1
                saw_empty = retried_view = False
            else:
                if row['read'] != prev['read'] + 1 or prev['outcome'] in TERMINAL:
                    raise ValueError('missing, repeated or sealed attempt')
                if any(row[k] != prev[k] for k in ('parent', 'daa')):
                    fresh_view += 1
                elif prev['outcome'] == 'empty-unsigned':
                    after_empty += 1
                elif prev['outcome'] != 'view-unavailable' or retried_view:
                    raise ValueError('unexpected same-view retry')
                if prev['outcome'] == 'view-unavailable':
                    retried_view = True
            if row['outcome'] == 'empty-unsigned':
                saw_empty = True
            if saw_empty and row['outcome'] == 'submitted':
                submissions_after_empty += 1
            unstable += not row['stable']
            counts[row['outcome']] += 1
            clocks[row['clock']] += 1
            prev = row
        except (KeyError, TypeError, ValueError) as exc:
            raise ValueError(f'line {number} {exc}') from exc
    if not prev:
        raise ValueError('no realtime EXEC polls')
    return dict(profile={k: prev[k] for k in PROFILE}, polls=sum(counts.values()), observedRounds=rounds,
                unobservedRounds=gaps, unstable=unstable, outcomes=dict(counts), clockSamples=dict(clocks),
                sameViewRetriesAfterEmpty=after_empty, viewChangesWithinRound=fresh_view,
                submittedAfterEmptyWithinRound=submissions_after_empty)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('log', type=Path)
    args = parser.parse_args()
    try:
        with args.log.open(encoding='utf-8') as stream:
            print(json.dumps(audit(stream), sort_keys=True))
    except (OSError, ValueError) as error:
        parser.error(str(error))
