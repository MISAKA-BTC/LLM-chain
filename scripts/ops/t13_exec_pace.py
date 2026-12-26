"""Measure BlockAdded arrival, never selection, market settlement or finality."""
import argparse
from collections import Counter
from math import ceil
import json
import re

SECOND = 1_000_000
ROUND = 10


def need(condition, reason):
    if not condition:
        raise ValueError(reason)


def integer(n):
    return type(n) is int and n >= 0


def digest(h):
    return isinstance(h, str) and re.fullmatch('[0-9a-f]{128}', h)


def pace(times, duration):
    bins = Counter(t // SECOND for t in times)
    gaps = [b - a for a, b in zip([0] + times, times + [duration * SECOND])]
    intervals = sorted(gaps[1:-1])
    return dict(p95_interval_us=intervals[ceil(len(intervals) * .95) - 1] if intervals else None,
                count=len(times), bps=len(times) / duration, empty=duration - len(bins),
                single=sum(n == 1 for n in bins.values()), peak=max(bins.values(), default=0),
                longest_gap_us=max(gaps), exact_bins=len(bins) == duration == len(times))


def analyze(rows):
    need(rows and all(r['event'] in ('ready', 'state', 'start', 'block', 'end') and
                      integer(r['us']) for r in rows), 'fault or invalid row')
    need(all(a['us'] <= b['us'] for a, b in zip(rows, rows[1:])), 'clock reversed')
    start, = [r for r in rows if r['event'] == 'start']
    end, = [r for r in rows if r['event'] == 'end']
    ports, duration, t = start['ports'], start['duration'], start['us']
    need(integer(duration) and 1 <= duration <= 86400, 'duration')
    stop = t + duration * SECOND
    need(stop <= end['us'] < stop + SECOND, 'truncated or stalled capture')
    need(len(set(ports)) == len(ports) >= 2 and
         all(integer(p) and 0 < p <= 65535 for p in ports), 'ports')
    peers = {p: [] for p in ports}
    payload, seen = {}, {}
    for r in rows:
        if r['event'] in ('start', 'end'):
            continue
        p = r['port']
        need(integer(p) and p in peers, 'unexpected peer')
        peers[p].append(r)
        if r['event'] != 'block':
            continue
        h = r['hash']
        ids = r['txids']
        need(digest(h) and all(integer(r[k]) for k in ('timestamp', 'algo', 'daa'))
             and (ids is None or isinstance(ids, list) and all(map(digest, ids))), 'block')
        meta = r['algo'], r['timestamp'], r['daa'], ids
        need(payload.setdefault(h, meta) == meta, 'hash metadata conflict')
        seen.setdefault(h, {}).setdefault(p, r['us'])
    report = dict(ports={}, duration_s=duration, start_ms=start['wallMs'])
    networks, sinks, final_sinks = set(), set(), set()
    for p, events in peers.items():
        ready, = [r for r in events if r['event'] == 'ready']
        states = [r for r in events if r['event'] == 'state']
        need(len(states) >= 2 and ready['subscription'] is not None and
             ready['us'] <= states[0]['us'] <= t and states[-1]['us'] >= end['us'],
             'missing subscription or boundary sample')
        need(all(b['us'] - a['us'] <= 8 * SECOND for a, b in zip(states, states[1:])),
             'missing state samples')
        for s in [ready] + states:
            need(digest(s['sink']), 'sink')
            networks.add(s['network'])
        sinks.add(states[0]['sink'])
        final_sinks.add(states[-1]['sink'])
        for k in ('accepted', 'refused', 'since', 'permits', 'next', 'executions', 'daa'):
            need(all(integer(s[k]) for s in states), 'missing lane health')
        need(all(type(s['open']) is bool for s in states), 'missing open flag')
        need(len({s['since'] for s in states}) == 1 and
             all(a[k] <= b[k] for a, b in zip(states, states[1:]) for k in ('accepted', 'refused')),
             'lane counters reset')
        blocks = [(r['us'] - t, r['hash']) for r in events if r['event'] == 'block'
                  and t <= r['us'] < stop]
        first = {}
        for us, h in blocks:
            if seen[h][p] >= t:
                first.setdefault(h, us)
        rounds = {h: us for h, us in first.items() if payload[h][0] == ROUND}
        ids = [i for h in rounds for i in payload[h][3] or []]
        report['ports'][p] = dict(
            all_blocks=pace(list(first.values()), duration),
            algo=Counter(payload[h][0] for h in first),
            repeats=len(blocks) - len(first), rounds=pace(list(rounds.values()), duration),
            round_txids=None if any(payload[h][3] is None for h in rounds)
            else dict(occurrences=len(ids), distinct=len(set(ids))),
            lane_open=all(s['open'] is True for s in states),
            samples=len(states), peaks={k: max(s[k] for s in states)
                                        for k in ('permits', 'next', 'executions')},
            deltas={k: states[-1][k] - states[0][k] for k in ('accepted', 'refused', 'daa')})
    need(len(networks) == 1, 'multiple networks')
    network, = networks
    need(re.fullmatch('devnet(-[0-9]+)?', network) and len(sinks) == 1, 'different starting views')
    common = sorted(max(obs.values()) - t for h, obs in seen.items()
                    if payload[h][0] == ROUND and len(obs) == len(ports)
                    and t <= min(obs.values()) and max(obs.values()) < stop)
    in_window = [obs for obs in seen.values() if t <= min(obs.values()) < stop]
    complete = [obs for obs in in_window if len(obs) == len(ports) and max(obs.values()) < stop]
    report.update(common_blocks=len(complete),
                  max_arrival_spread_us=max((max(o.values()) - min(o.values()) for o in complete),
                                            default=None),
                  network=network, equal_end_sinks=len(final_sinks) == 1,
                  common_rounds=pace(common, duration),
                  unique_blocks=len(in_window))
    report['one_round_per_second_observed'] = (
        report['equal_end_sinks'] and report['common_rounds']['exact_bins']
        and all(p['rounds']['exact_bins'] and p['lane_open'] for p in report['ports'].values()))
    return report


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('trace')
    with open(parser.parse_args().trace) as stream:
        print(json.dumps(analyze([json.loads(line) for line in stream]), indent=2))
