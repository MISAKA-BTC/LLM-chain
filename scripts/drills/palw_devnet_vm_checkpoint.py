"""Checkpoint a stopped devnet VM disk into a bounded directory of raw images."""
import argparse
import json
import os
from pathlib import Path
import shutil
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


def recover_staging(store):
    stage = store / '.misaka-vm-checkpoint-v1'
    if not os.path.lexists(stage):
        return
    if stage.is_symlink() or not stage.is_dir():
        raise ValueError('unexpected VM checkpoint staging path')
    metadata, copy = stage / 'receipt', stage / 'copy'
    entries = set(stage.iterdir())
    if entries - {metadata, copy} or any(not stat.S_ISREG(p.lstat().st_mode) for p in entries):
        raise ValueError('unexpected VM checkpoint staging contents')
    if metadata in entries:
        record = json.loads(metadata.read_text())
        name = record['image']
        if Path(name).name != name or not name.endswith('.raw'):
            raise ValueError('invalid VM checkpoint staging receipt')
        target = store / name
        if os.path.lexists(target):
            receipt = target.with_suffix('.raw.json')
            if copy.exists():
                if target.is_symlink() or not target.samefile(copy):
                    raise ValueError('VM checkpoint staging conflicts with published image')
                if not os.path.lexists(receipt):
                    os.link(metadata, receipt)
                    sync_path(store)
            if receipt.is_symlink() or not receipt.is_file() or not receipt.samefile(metadata):
                raise ValueError('published VM checkpoint has a conflicting receipt')
        copy.unlink(missing_ok=True)
        metadata.unlink()
    elif entries:
        raise ValueError('missing VM checkpoint staging receipt')
    stage.rmdir()
    sync_path(store)


def checkpoint(source, target, reason, max_generations, max_bytes, min_free):
    if target.suffix != '.raw' or not reason.strip():
        raise ValueError('a .raw destination and a retention reason are required')
    source = source.resolve(strict=True)
    before = source.stat()
    if not stat.S_ISREG(before.st_mode):
        raise ValueError('source must be a stopped regular disk image')
    store = target.parent.resolve(strict=True)
    target = store / target.name
    if min(min_free, max_bytes, max_generations) < 0:
        raise ValueError('VM checkpoint budgets must be nonnegative')
    # Recover an interrupted copy before reserving bytes for its replacement.
    with volume_writer(store, 0) as lock:
        recover_staging(store)
        count, logical = generation_budget(store, before.st_size, max_generations, max_bytes)
        receipt = target.with_suffix('.raw.json')
        if os.path.lexists(target) or os.path.lexists(receipt):
            raise ValueError('VM checkpoint name already in use')
        if shutil.disk_usage(store).free < min_free + before.st_size:
            raise ValueError('insufficient volume reserve for VM checkpoint')
        record = dict(source=str(source), image=target.name, logicalBytes=before.st_size, retentionReason=reason)
        stage = store / '.misaka-vm-checkpoint-v1'
        # Publish complete recovery metadata before starting the large copy.
        with tempfile.TemporaryDirectory(dir=store) as tmp:
            metadata = Path(tmp) / 'receipt'
            metadata.write_text(json.dumps(record))
            sync_path(metadata)
            sync_path(tmp)
            os.rename(tmp, stage)
        sync_path(store)
        copy = stage / 'copy'
        try:
            subprocess.run(['cp', *(['-c'] if sys.platform == 'darwin' else []), str(source), str(copy)],
                           pass_fds=(lock.fileno(),), check=True)
            after = source.stat()
            if ((before.st_dev, before.st_ino, before.st_size, before.st_mtime_ns, before.st_ctime_ns)
                    != (after.st_dev, after.st_ino, after.st_size, after.st_mtime_ns, after.st_ctime_ns)
                    or copy.stat().st_size != before.st_size):
                raise ValueError('VM source changed during checkpoint')
            sync_path(copy)
            sync_path(stage)
            os.link(copy, target)
            sync_path(store)
        finally:
            recover_staging(store)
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
