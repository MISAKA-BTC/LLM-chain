"""Summarize completed history-retention periods from the two pruned peers' run logs."""
import argparse
import hashlib
import json
from pathlib import Path
import re

from protected_claim_observation import require

RUNTIME = re.compile(rb'PALW storage runtime: peer=([a-f0-9-]{36}) genesis=([a-f0-9]{128}) params=([a-f0-9]{64}) '
                     rb'archival=(true|false) storage_cap_bytes=(None|Some\((\d+)\))')
PREFIX = re.compile(rb'PALW prefix GC: point=([a-f0-9]{128}) checkpoint=([a-f0-9]{128}) checkpoint_daa=(\d+) '
                    rb'rows=(\d+) drained=(true|false) next_expiry=(None|Some\((\d+)\))')
HELD = re.compile(rb'PALW prefix GC held: reason=([A-Z_]+)')
ROCKS = re.compile(rb'PALW GC RocksDB: checkpoint=([a-f0-9]{128}) live_sst_bytes=(None|Some\((\d+)\)) '
                   rb'pending_compaction_bytes=(None|Some\((\d+)\))')
MATERIAL = re.compile(rb'GC removed_groups=(\d+) unlinked_allocated_bytes=(\d+) volume_free_before=(\d+) volume_free_after=(\d+)')


MATERIAL_AT_DAA = re.compile(MATERIAL.pattern + rb' virtual_daa=(\d+) free_prompt_removed=(\d+)')
INVENTORY = re.compile(rb'GC inventory virtual_daa=(\d+) pending_groups=(\d+) pending_bytes=(\d+) free_prompt_removed=(\d+)')


def observe(path, first, end, period):
    digest = hashlib.sha256()
    windows = [dict(reclaimedRows=0, lastDrained=None, drainedThroughBoundary=None) for _ in range((end - first) // period)]
    last_daa = None
    coverage_start = coverage_end = False
    physical = []
    holds = {}
    checkpoint = None
    runtime = None
    last_prefix = None
    with path.open('rb') as stream:
        for line in stream:
            digest.update(line)
            startup = RUNTIME.search(line)
            if startup:
                identity = dict(peer=startup[1].decode(), genesis=startup[2].decode(), params=startup[3].decode(),
                                archival=startup[4] == b'true', capBytes=int(startup[6]) if startup[6] else None)
                require(runtime is None or runtime == identity, 'run log contains multiple node identities or storage settings')
                runtime = identity
            held = HELD.search(line)
            if held:
                reason = held[1].decode()
                holds[reason] = holds.get(reason, 0) + 1
            sample = ROCKS.search(line)
            if sample and checkpoint == sample[1] and first <= last_daa < end:
                window = windows[(last_daa - first) // period]
                for field, value in [('peakLiveSstBytes', sample[3]), ('peakPendingCompactionBytes', sample[5])]:
                    if value is not None:
                        window[field] = max(window.get(field, 0), int(value))
            point = PREFIX.search(line)
            if point:
                daa, removed = int(point[3]), int(point[4])
                drained = point[5] == b'true'
                next_expiry = int(point[7]) if point[7] is not None else None
                require(drained == (next_expiry is None or next_expiry >= daa), 'GC deadline contradicts its drain indicator')
                require(last_daa is None or daa >= last_daa, 'retention checkpoint went backwards')
                last_daa, checkpoint = daa, point[2]
                last_prefix = dict(checkpointDaa=daa, drained=drained, nextExpiry=next_expiry)
                coverage_start |= daa <= first
                coverage_end |= daa >= end
                if daa >= first + period:
                    index = min((daa - first) // period, len(windows)) - 1
                    boundary = first + (index + 1) * period
                    window = windows[index]
                    # Use the first checkpoint reaching this boundary, including its subsequent GC batches.
                    if 'boundaryCheckpointDaa' not in window or window['boundaryCheckpointDaa'] == daa:
                        require(window.get('boundaryCheckpoint', point[2].decode()) == point[2].decode(),
                                'different checkpoints at the retention boundary share a DAA score')
                        window.update(boundaryDaa=boundary, boundaryCheckpointDaa=daa, boundaryCheckpoint=point[2].decode(),
                                      boundaryNextExpiry=next_expiry, drainedThroughBoundary=next_expiry is None or next_expiry >= boundary)
                if first <= daa < end:
                    row = windows[(daa - first) // period]
                    row['reclaimedRows'] += removed
                    row.update(lastCheckpoint=point[2].decode(), lastCheckpointDaa=daa, lastDrained=drained)
            event = MATERIAL.search(line)
            if event and last_daa is not None and first <= last_daa < end:
                groups, allocated, before, after = map(int, event.groups())
                physical.append(dict(checkpointDaaAtPreviousSample=last_daa, removedGroups=groups,
                                     unlinkedAllocatedBytes=allocated, volumeFreeBefore=before, volumeFreeAfter=after))
    return dict(log=str(path.resolve()), sha256=digest.hexdigest(), runtime=runtime, covered=coverage_start and coverage_end,
                periods=windows, materialCollections=physical, heldTicksAcrossLog=holds, lastPrefix=last_prefix)


def paid_material_cycles(paths, genesis, params, peer_ids, start, period):
    """Identify two consecutive real retention windows with a drained prefix and physical material GC."""
    require(len(paths) == len(peer_ids) == 2 and len(set(peer_ids)) == 2
            and type(start) is int and start >= 0 and type(period) is int and period > 0,
            'expected two pruned peers and a positive observed retention period')
    require(not paths[0].samefile(paths[1]), 'expected two distinct pruned logs')
    # The signed deadline is inclusive. Ignore collections before the first
    # original could actually be eligible for retirement.
    first_eligible = start + period + 1
    events = {}
    inventories = {}
    latest = {}
    for path, peer in zip(paths, peer_ids):
        with path.open('rb') as stream:
            for line in stream:
                inventory = INVENTORY.search(line)
                if inventory:
                    daa, groups, pending, removed = map(int, inventory.groups())
                    row = dict(peer=peer, daa=daa, pendingGroups=groups, pendingBytes=pending, freePromptRemoved=removed)
                    latest[peer] = row
                    if daa >= first_eligible:
                        window = (daa - first_eligible) // period
                        inventories.setdefault(window, {})[peer] = row
                event = MATERIAL_AT_DAA.search(line)
                if event:
                    groups, allocated, before, after, daa, removed = map(int, event.groups())
                    if daa >= first_eligible and 0 < removed <= groups and min(allocated, after - before) > 0:
                        window = (daa - first_eligible) // period
                        events.setdefault(window, []).append(dict(peer=peer, daa=daa, groups=groups, freePromptRemoved=removed,
                            allocatedBytes=allocated, freeBefore=before, freeAfter=after))
    result = dict(passed=False, retentionDaa=period, acceptedDaa=start, firstEligibleDaa=first_eligible,
                  latestInventory=latest)

    def drained(row):
        return row is not None and row['pendingGroups'] == row['pendingBytes'] == 0

    if not all(drained(latest.get(peer)) for peer in peer_ids):
        return result
    # A pass that leaves a backlog can be followed by another pass in the same
    # window. Count a window only after both peers drain their eligible material.
    complete = set()
    for index, samples in events.items():
        inventory = inventories.get(index, {})
        if not all(drained(inventory.get(peer)) for peer in peer_ids):
            continue
        verified = {sample['peer'] for sample in samples if sample['daa'] <= inventory[sample['peer']]['daa']}
        if verified == set(peer_ids):
            complete.add(index)
    for index in sorted((i for i in complete if i+1 in complete), reverse=True):
        first = first_eligible + period * index
        end = first + 2 * period
        if any(row['daa'] < end for row in latest.values()):
            continue
        peers = [observe(path, first, end, period) for path in paths]
        for peer, want_id in zip(peers, peer_ids):
            runtime = peer['runtime']
            require(runtime and runtime['peer'] == want_id and not runtime['archival'] and runtime['capBytes']
                    and runtime['genesis'] == genesis and runtime['params'] == params,
                    'retention log is outside the two paid pruned peers')
        if not all(peer['covered'] and peer['lastPrefix']['drained'] and all(window['drainedThroughBoundary'] is True
                   for window in peer['periods']) for peer in peers):
            continue
        windows = []
        for i in (index, index+1):
            physical = events[i]
            windows.append(dict(fromDaa=first_eligible + i * period, untilDaa=first_eligible + (i+1) * period,
                endingInventory=inventories[i], materialCollections=physical, maximumObservedFreeGainBytes=max(x['freeAfter']-x['freeBefore'] for x in physical)))
        return dict(result, passed=True, windows=windows, peers=peers)
    return result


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
    identities = [row['runtime'] for row in peers]
    same_profile = (all(i and not i['archival'] and i['capBytes'] for i in identities)
                    and identities[0]['peer'] != identities[1]['peer']
                    and identities[0]['genesis'] == identities[1]['genesis'] and identities[0]['params'] == identities[1]['params'])
    passed = same_profile and all(peer['covered'] and all(w['reclaimedRows'] > 0 and w['drainedThroughBoundary'] for w in peer['periods']) for peer in peers)
    print(json.dumps(dict(fromDaa=args.from_daa, endDaa=end, retentionDaa=args.retention_daa,
                          prefixHistoryDrained=passed, peers=peers), indent=2))
    raise SystemExit(0 if passed else 1)
