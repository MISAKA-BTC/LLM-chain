"""Measure cold rolling snapshot allocation using three preserved S3 retention generations."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
from unittest.mock import patch

import palw_devnet_snapshot as snapshots
from palw_devnet_storage import storage_report


def measure(store, scratch_parent):
    generations = [
        'ef7c7a37e92c440fa3ef4f487455f1b8',
        '72e6a8b458184ee6ab3b67ac939f918b',
        'bda15b77344d4277b7a1a63c690da3a1',
    ]
    retention = Path('run-1795508221092963000/peer-0/misaka-testnet-12/palw-retention')
    floor = 12 << 30
    with tempfile.TemporaryDirectory(dir=scratch_parent) as directory:
        root = Path(directory)
        home = root / 'home'
        home.mkdir()
        samples = []
        real_sync = snapshots.sync_path

        def sample_after_sync(path):
            real_sync(path)
            if path.is_dir():
                free = shutil.disk_usage(root).free
                allocated = int(subprocess.check_output(['du', '-sk', root]).split()[0]) * 1024
                if free < floor or allocated > 30_000_000_000:
                    raise RuntimeError('snapshot exceeded the fixture storage budget')
                samples.append((allocated, free))

        identifiers = []
        inventories = []
        for index, generation in enumerate([generations[0], *generations]):
            source = store / generation / 'data'
            for name in ('run.json', 'environment.json', 'current'):
                shutil.copyfile(source / name, home / name)
            run = snapshots.latest(home).name
            (home / run).mkdir(exist_ok=True)
            for name in ('exit.json', 'node-build.json'):
                shutil.copyfile(source / run / name, home / run / name)
            if (home / retention).exists():
                shutil.rmtree(home / retention)
            (home / retention).parent.mkdir(parents=True, exist_ok=True)
            snapshots.copy_stopped_tree(source / retention, home / retention, min_free_bytes=floor)
            with patch.object(snapshots, 'sync_path', sample_after_sync), snapshots.lifecycle_lock(home):
                result = snapshots.snapshot(home, rolling=index > 0, min_free_bytes=floor)
            identifiers.append(result['snapshot'])
            inventories.append(snapshots.inventory(source / retention, source / retention))

        retained = {p.name for p in (root / '.home.snapshots').iterdir()}
        assert retained == {identifiers[0], *identifiers[-2:]}
        usage = storage_report(home)['uniqueFiles']
        for index in (2, 0):
            with snapshots.lifecycle_lock(home):
                snapshots.restore(home, identifiers[index], min_free_bytes=floor)
            assert snapshots.inventory(home / retention, home / retention) == inventories[index]
        return dict(
            subset='peer-0 PALW retention, input identity and native stopped-run markers',
            sourceGenerations=generations, rollingSnapshotsCreated=3, rollingRetained=2, pinnedRetained=1,
            restoredAndComparedToSourceDaa=[8667, 8602], directorySyncSamples=len(samples),
            peakSampledAllocationBytes=max(size for size, _ in samples),
            minimumSampledVolumeFreeBytes=min(free for _, free in samples), postRotationUsage=usage,
        )


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('snapshots', type=Path)
    parser.add_argument('--scratch-parent', type=Path, default=Path(tempfile.gettempdir()))
    args = parser.parse_args()
    print(json.dumps(measure(args.snapshots, args.scratch_parent), indent=2))
