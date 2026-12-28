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
UNSIGNED = {'empty-unsigned', 'deferred-unsigned'}
CHANGED = {'changed-parent', 'changed-daa', 'changed-generation'}
STATIC_HOLDS = {'outside-origin', 'protected'}
CLOCK_HOLDS = STATIC_HOLDS | {'ahead-of-clock', 'expired', 'no-control'}
OUTCOMES = TERMINAL | UNSIGNED | CHANGED | {
    'clock-held', 'slice-slot', 'view-unavailable', 'no-tx-permit', 'other-bond', 'already-used', 'plan-mismatch',
}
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
    if row['outcome'] == 'clock-held':
        # This records a decision before the permit read. The two static
        # calendar exclusions do not sample the selected parent's clock.
        if not row['stable'] or row['clock'] not in CLOCK_HOLDS:
            raise ValueError('unconfirmed clock hold')
        if (row['clock'] in STATIC_HOLDS) != (row['rateClockMs'] is None):
            raise ValueError('inconsistent clock hold sample')


def check_wake(row, prev):
    """Accept legacy streams, but do not infer demand from a missing snapshot."""
    if ('wake' in row) != ('arrivals' in row) or prev and ('wake' in row) != ('wake' in prev):
        raise ValueError('mixed or partial wake evidence')
    versioned = 'emptyGeneration' in row
    if (versioned != ('publicationChange' in row)
            or prev and versioned != ('emptyGeneration' in prev)):
        raise ValueError('mixed or partial publication evidence')
    if versioned:
        if 'wake' not in row:
            raise ValueError('publication sample without wake reason')
        generation = row['emptyGeneration']
        if row['outcome'] in UNSIGNED:
            if not uint(generation):
                raise ValueError('missing empty template generation')
        elif generation is not None:
            raise ValueError('unexpected empty template generation')
        change = row['publicationChange']
        if row['wake'] == 'new-publication':
            if (prev is None or prev['outcome'] not in UNSIGNED
                    or type(change) is not list or len(change) != 3
                    or not all(map(uint, change[:2])) or type(change[2]) is not bool
                    or change[0] != prev['emptyGeneration']
                    or (change[0] == change[1] and not change[2])):
                raise ValueError('missing or unchanged publication')
        elif change is not None:
            raise ValueError('unexpected publication change')
    if 'wake' not in row:
        return 'unobserved'
    counters = row['arrivals']
    if type(counters) is not list or len(counters) != 3 or not all(map(uint, counters)):
        raise ValueError('expected high, low and template revision')
    if prev is None or row['round'] != prev['round']:
        allowed = ('initial',)
    elif any(row[k] != prev[k] for k in ('parent', 'daa')):
        allowed = ('new-view',)
    elif prev['outcome'] in CHANGED:
        allowed = ('retry-changed',)
    elif prev['outcome'] == 'view-unavailable':
        allowed = ('retry-view',)
    elif prev['outcome'] in UNSIGNED:
        allowed = ('candidate-lost',)
        if versioned:
            allowed += ('new-publication',)
        if counters != prev['arrivals']:
            allowed += ('demand',)
    else:
        allowed = ()
    if row['wake'] not in allowed:
        raise ValueError('inconsistent wake reason or unchanged demand')
    if row['wake'] == 'demand' and counters[:2] == prev['arrivals'][:2]:
        return 'template-only'
    return row['wake']


def audit(lines):
    prev = None
    counts, clocks, wakes = Counter(), Counter(), Counter()
    outcomes_by_round, clocks_by_round, holds_by_reason = Counter(), Counter(), Counter()

    max_clock_shortfall_ms = None
    submitted_after_hold = 0

    def close_round(last):
        nonlocal max_clock_shortfall_ms
        # Use the last observation, never multiply an empty slot by its retries.
        outcomes_by_round[last['outcome']] += 1
        clocks_by_round[last['clock'] if last['stable'] else 'unstable'] += 1
        # Older producers reported a post-attempt clock. A blocked
        # sample by itself says nothing about whether a permit was read.
        if last['outcome'] == 'clock-held':
            holds_by_reason[last['clock']] += 1
            if last['clock'] == 'ahead-of-clock':
                # Both quantities are relative to the rate-clock origin.
                # A slot shortfall is not a wall-time forecast.
                missing_ms = last['slot'] * 1000 - last['rateClockMs']
                max_clock_shortfall_ms = max(max_clock_shortfall_ms or 0, missing_ms)

    rounds = gaps = unstable = after_empty = fresh_view = submissions_after_empty = 0
    for number, line in enumerate(lines, 1):
        if 'TX09_CLOCK_UNAVAILABLE realtime EXEC poll' in line:
            raise ValueError(f'line {number} missing monotonic sample')
        if 'TX09_EXEC_POLL' not in line:
            continue
        try:
            row = json.loads(line.split(MARK, 1)[-1], object_pairs_hook=unique)
            validate(row)
            wakes[check_wake(row, prev)] += 1
            if prev:
                if any(row[k] != prev[k] for k in PROFILE):
                    raise ValueError('profile changed')
                if row['ns'] < prev['ns'] or row['round'] < prev['round']:
                    raise ValueError('time or round regression')
            if not prev or row['round'] != prev['round']:
                if row['read'] != 1:
                    raise ValueError('missing first attempt')
                if prev:
                    close_round(prev)
                    gaps += row['round'] - prev['round'] - 1
                rounds += 1
                saw_empty = saw_hold = retried_view = False
            else:
                if row['read'] != prev['read'] + 1 or prev['outcome'] in TERMINAL:
                    raise ValueError('missing, repeated or sealed attempt')
                if row.get('wake') == 'new-publication' or any(row[k] != prev[k] for k in ('parent', 'daa')):
                    fresh_view += 1
                elif prev['outcome'] in UNSIGNED:
                    after_empty += 1
                elif prev['outcome'] in CHANGED:
                    # Legacy producers cannot issue this retry. Require
                    # explicit evidence even if the preceding pair matches.
                    if row.get('wake') != 'retry-changed':
                        raise ValueError('missing interrupted lookup evidence')
                elif prev['outcome'] != 'view-unavailable' or retried_view:
                    raise ValueError('unexpected same-view retry')
                if prev['outcome'] == 'view-unavailable':
                    retried_view = True
            if row['outcome'] == 'clock-held':
                saw_hold = True
            if saw_hold and row['outcome'] == 'submitted':
                submitted_after_hold += 1
            if row['outcome'] in UNSIGNED:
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
    close_round(prev)
    return dict(profile={k: prev[k] for k in PROFILE}, polls=sum(counts.values()), observedRounds=rounds,
                lastOutcomeByRound=dict(outcomes_by_round), lastClockByRound=dict(clocks_by_round),
                clockHeldRoundsByReason=dict(holds_by_reason),
                maxFinalClockShortfallMs=max_clock_shortfall_ms, submittedAfterClockHoldWithinRound=submitted_after_hold,
                unobservedRounds=gaps, unstable=unstable, outcomes=dict(counts), clockSamples=dict(clocks),
                sameViewRetriesAfterEmpty=after_empty, viewChangesWithinRound=fresh_view,
                submittedAfterEmptyWithinRound=submissions_after_empty, wakeReasons=dict(wakes))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('log', type=Path)
    args = parser.parse_args()
    try:
        with args.log.open(encoding='utf-8') as stream:
            print(json.dumps(audit(stream), sort_keys=True))
    except (OSError, ValueError) as error:
        parser.error(str(error))
