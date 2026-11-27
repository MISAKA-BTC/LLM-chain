"""Measure actual allocation and volume free space while retiring one cold fixture."""
import argparse
import errno
import json
import os
from pathlib import Path
import shutil
import tempfile
from unittest.mock import patch

import palw_devnet_snapshot as snapshots


def measure(parent):
    with tempfile.TemporaryDirectory(dir=parent) as directory:
        root = Path(directory)
        home = root / 'home'
        home.mkdir()
        (home / 'validator-state.json').write_bytes(b'held')
        store = root / '.home.snapshots'

        def sample():
            return dict(allocatedBytes=sum(p.stat().st_blocks * 512 for p in root.rglob('*') if p.is_file()),
                        volumeFreeBytes=shutil.disk_usage(root).free)

        report = {}
        remove = shutil.rmtree

        def retire(path):
            if path.name != 'retired':
                return remove(path)
            report['beforeRetirement'] = sample()
            remove(path)
            report['afterRetirement'] = sample()

        ids = []
        # Independent full copies isolate physical reclamation from shared APFS extents.
        with patch.object(snapshots, 'stopped', return_value={'profile': 'fixture'}), patch.object(
                snapshots, 'clone_regular_file', side_effect=OSError(errno.ENOTSUP, 'full copy fixture')), patch.object(
                snapshots.shutil, 'rmtree', side_effect=retire):
            for _ in range(3):
                (home / 'payload').write_bytes(os.urandom(8 << 20))
                with snapshots.lifecycle_lock(home):
                    ids.append(snapshots.snapshot(home, rolling=True)['snapshot'])
        if {p.name for p in store.iterdir()} != set(ids[1:]):
            raise ValueError('unexpected retained generations')
        for generation in ids[1:]:
            if (store / generation / 'data/validator-state.json').read_bytes() != b'held':
                raise ValueError('lost retained signing history')
        return report


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--volume-directory', type=Path, required=True)
    print(json.dumps(measure(parser.parse_args().volume_directory.resolve()), indent=2))
