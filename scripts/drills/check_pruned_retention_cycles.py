"""Summarize completed history-retention periods from the two pruned peers' run logs."""
import argparse
import hashlib
import json
from pathlib import Path
import re

from protected_claim_observation import require

PREFIX = re.compile(rb'PALW prefix GC: point=([a-f0-9]{128}) checkpoint=([a-f0-9]{128}) checkpoint_daa=(\d+) '
                    rb'rows=(\d+) drained=(true|false) next_expiry=(None|Some\((\d+)\))')
MATERIAL = re.compile(rb'GC removed_groups=(\d+) unlinked_allocated_bytes=(\d+) volume_free_before=(\d+) volume_free_after=(\d+)')


def observe(path, first, end, period):
    digest = hashlib.sha256()
    windows = [dict(reclaimedRows=0, lastDrained=None) for _ in range((end - first) // period)]
    last_daa = None
    coverage_start = coverage_end = False
    physical = []
    with path.open('rb') as stream:
        for line in stream:
            digest.update(line)
            point = PREFIX.search(line)
            if point:
                daa, removed = int(point[3]), int(point[4])
                drained = point[5] == b'true'
                require(drained == (point[7] is None or int(point[7]) >= daa), 'GC deadline contradicts its drain indicator')
                require(last_daa is None or daa >= last_daa, 'retention checkpoint went backwards')
                last_daa = daa
                coverage_start |= daa <= first
                coverage_end |= daa >= end
                if first <= daa < end:
                    row = windows[(daa - first) // period]
                    row['reclaimedRows'] += removed
                    row.update(lastCheckpoint=point[2].decode(), lastCheckpointDaa=daa, lastDrained=drained)
            event = MATERIAL.search(line)
            if event and last_daa is not None and first <= last_daa < end:
                groups, allocated, before, after = map(int, event.groups())
                physical.append(dict(checkpointDaaAtPreviousSample=last_daa, removedGroups=groups,
                                     unlinkedAllocatedBytes=allocated, volumeFreeBefore=before, volumeFreeAfter=after))
    return dict(log=str(path.resolve()), sha256=digest.hexdigest(), covered=coverage_start and coverage_end,
                periods=windows, materialCollections=physical)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('logs', nargs=2, type=Path, metavar='PRUNED_LOG')
    parser.add_argument('--from-daa', type=int, required=True)
    parser.add_argument('--retention-daa', type=int, required=True)
    parser.add_argument('--periods', type=int, required=True)
    args = parser.parse_args()
    require(args.from_daa >= 0 and args.retention_daa > 0 and args.periods >= 2, 'expected multiple positive retention periods')
    require(not args.logs[0].samefile(args.logs[1]), 'expected logs from distinct peers')
    end = args.from_daa + args.periods * args.retention_daa
    peers = [observe(p, args.from_daa, end, args.retention_daa) for p in args.logs]
    passed = all(peer['covered'] and all(w['reclaimedRows'] > 0 and w['lastDrained'] for w in peer['periods']) for peer in peers)
    print(json.dumps(dict(fromDaa=args.from_daa, endDaa=end, retentionDaa=args.retention_daa,
                          prefixHistoryDrained=passed, peers=peers), indent=2))
    raise SystemExit(0 if passed else 1)
