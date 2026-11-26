"""Measure stopped S3 data generations and the three node homes at their recorded tips."""
import argparse
import json
from pathlib import Path

from palw_devnet_storage import empty_usage, measure_tree, private_extent_reader


EVIDENCE = Path(__file__).resolve().parents[2] / 'docs/evidence/palw/tfo3-genesis-award-2026-11-24'
FIELDS = ('logicalBytes', 'allocatedBytes', 'scopePrivateBytes')


def totals(groups):
    total = {}
    for field in FIELDS:
        values = [row[field] for row in groups.values()]
        total[field] = sum(values) if None not in values else None
    return total


def difference(start, end):
    return {field: end[field] - start[field] if None not in (start[field], end[field]) else None for field in FIELDS}


def measure(pool):
    cold = json.loads((EVIDENCE / 's3-cold-award-settlement.json').read_bytes())
    settled = json.loads((EVIDENCE / 's3-settled-8703.json').read_bytes())
    points = []
    for generation in cold['generations']:
        points.append((generation['generation'], generation['generationDaa']))
    points.append((settled['settledGeneration'], settled['cold']['award']['sinkDaa']))
    if [daa for _, daa in points] != [8602, 8667, 8703]:
        raise ValueError('unexpected saved S3 generations')
    read_private = private_extent_reader()
    snapshots = []
    intervals = []
    for generation, daa in points:
        root = (pool / generation / 'data').resolve(strict=True)
        groups = measure_tree(root, read_private, None)
        peers = []
        for index in range(3):
            peer = (root / 'run-1795508221092963000' / f'peer-{index}').resolve(strict=True)
            by_kind = measure_tree(peer, read_private, None)
            if not by_kind.get('consensusSst', {}).get('allocatedBytes'):
                raise ValueError(f'missing consensus tables for peer {index} at {daa}')
            consensus = peer / 'misaka-testnet-12/datadir/consensus/consensus-001'
            options = max(consensus.glob('OPTIONS-*'), key=lambda path: int(path.name.split('-')[1]))
            settings = dict(line.strip().split('=', 1) for line in options.read_text().splitlines() if '=' in line)
            peers.append(dict(**totals(by_kind), wal=by_kind['wal'], consensusSst=by_kind['consensusSst'],
                              consensusWalCompression=settings['wal_compression'], optionsFile=options.name))
        current = dict(generation=generation, daa=daa, byCategory=groups, total=totals(groups), peers=peers)
        if snapshots:
            prior = snapshots[-1]
            span = daa - prior['daa']
            delta = difference(prior['total'], current['total'])
            categories = {key: difference(prior['byCategory'].get(key, empty_usage()), groups.get(key, empty_usage()))
                          for key in sorted(prior['byCategory'].keys() | groups.keys())}
            intervals.append(dict(fromDaa=prior['daa'], toDaa=daa, delta=delta, categoryDeltas=categories,
                                  allocatedBytesPerDaa=delta['allocatedBytes'] / span,
                                  peerAllocatedBytesPerDaa=[(end['allocatedBytes'] - start['allocatedBytes']) / span
                                                            for start, end in zip(prior['peers'], peers)]))
        snapshots.append(current)
    return dict(snapshots=snapshots, intervals=intervals)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('snapshot_pool', type=Path)
    print(json.dumps(measure(parser.parse_args().snapshot_pool), indent=2))
