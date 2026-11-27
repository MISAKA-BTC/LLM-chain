"""Checkpoint a stopped devnet VM disk into a bounded directory of raw images."""
import argparse
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile

from palw_devnet_snapshot import sync_path
from palw_devnet_volume import volume_writer


def generation_budget(store, incoming, max_generations, max_bytes):
    files = [p for p in store.iterdir() if p.name.endswith('.raw')]
    sizes = []
    for path in files:
        metadata = path.lstat()
        if not stat.S_ISREG(metadata.st_mode):
            raise ValueError(f'unexpected VM image entry: {path}')
        sizes.append(metadata.st_size)
    if len(files) + 1 > max_generations or sum(sizes) + incoming > max_bytes:
        raise ValueError(f'VM image budget exceeded: {len(files) + 1} generations, {sum(sizes) + incoming} logical bytes')
    return len(files), sum(sizes)


def checkpoint(source, target, reason, max_generations, max_bytes, min_free):
    if target.suffix != '.raw' or not reason.strip():
        raise ValueError('a .raw destination and a retention reason are required')
    source = source.resolve(strict=True)
    before = source.stat()
    if not stat.S_ISREG(before.st_mode):
        raise ValueError('source must be a stopped regular disk image')
    store = target.parent.resolve(strict=True)
    target = store / target.name
    # Budget the full copy even on clone-capable filesystems.
    with volume_writer(store, min_free, before.st_size):
        count, logical = generation_budget(store, before.st_size, max_generations, max_bytes)
        receipt = target.with_suffix('.raw.json')
        if os.path.lexists(target) or os.path.lexists(receipt):
            raise ValueError('VM checkpoint name already in use')
        with tempfile.NamedTemporaryFile(dir=store, suffix='.raw') as tmp:
            subprocess.run(['cp', *(['-c'] if sys.platform == 'darwin' else []), str(source), tmp.name], check=True)
            after = source.stat()
            if ((before.st_dev, before.st_ino, before.st_size, before.st_mtime_ns, before.st_ctime_ns)
                    != (after.st_dev, after.st_ino, after.st_size, after.st_mtime_ns, after.st_ctime_ns)
                    or Path(tmp.name).stat().st_size != before.st_size):
                raise ValueError('VM source changed during checkpoint')
            # cp may replace the temporary inode when cloning.
            sync_path(tmp.name)
            record = dict(source=str(source), image=target.name, logicalBytes=before.st_size, retentionReason=reason)
            with receipt.open('x') as out:
                json.dump(record, out)
                out.flush()
                os.fsync(out.fileno())
            sync_path(store)
            os.link(tmp.name, target)
        sync_path(store)
        return dict(record, generations=count + 1, retainedLogicalBytes=logical + before.st_size)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path)
    parser.add_argument('destination', type=Path)
    parser.add_argument('--pin-reason', required=True)
    parser.add_argument('--max-generations', type=int, required=True)
    parser.add_argument('--max-bytes', type=int, required=True)
    parser.add_argument('--min-free-bytes', type=int, required=True)
    args = parser.parse_args()
    try:
        print(json.dumps(checkpoint(args.source, args.destination, args.pin_reason, args.max_generations,
                                    args.max_bytes, args.min_free_bytes)))
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f'{error}\n')


if __name__ == '__main__':
    main()
