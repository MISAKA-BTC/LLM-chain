"""Prepare an independent, content-verified working copy of a stopped Testnet12 DB."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import stat
import tempfile



def file_inventory(directory):
    if directory.is_symlink() or not directory.is_dir():
        raise ValueError(f'expected a DB directory: {directory}')
    files = {}
    for path in directory.rglob('*'):
        info = path.lstat()
        if stat.S_ISREG(info.st_mode):
            files[str(path.relative_to(directory))] = info
        elif not stat.S_ISDIR(info.st_mode):
            raise ValueError(f'unsupported DB entry: {path}')
    return files


def prepare(backup, pin, parent, floor):
    # The archive overlay only needs file_inventory and never starts the copy path.
    from palw_devnet_snapshot import copy_stopped_tree
    from rfc12_acceptance_observe import sha256_file

    backup, parent = backup.resolve(strict=True), parent.resolve(strict=True)
    if parent.is_relative_to(backup) or floor < 0:
        raise ValueError('select an output directory outside the backup and a nonnegative reserve')
    manifest = (backup / 'files.json').read_bytes()
    if hashlib.sha256(manifest).hexdigest() != pin:
        raise ValueError('stopped DB inventory differs from the pinned SHA-256')
    expected = json.loads(manifest)
    source = backup / 'datadir'
    original = file_inventory(source)
    if not original or original.keys() != expected.keys():
        raise ValueError('stopped DB file set differs from the pinned inventory')
    for name, (size, digest) in expected.items():
        if type(size) is not int or size != original[name].st_size or not re.fullmatch('[0-9a-f]{64}', digest):
            raise ValueError(f'invalid pinned file metadata: {name}')

    # Unique staging directory. The completion receipt is published only after
    # every copied file has an independent inode and matches the pinned bytes.
    with tempfile.TemporaryDirectory(dir=parent, prefix='.migration-copy-') as staging:
        stage = Path(staging)
        target = stage / 'datadir'
        copy_stopped_tree(source, target, min_free_bytes=floor)
        copied = file_inventory(target)
        if copied.keys() != original.keys():
            raise ValueError('incomplete DB copy')
        for name, info in copied.items():
            old = original[name]
            if (old.st_dev, old.st_ino) == (info.st_dev, info.st_ino):
                raise ValueError(f'copy aliases original: {name}')
            if info.st_size != expected[name][0] or sha256_file(target / name) != expected[name][1]:
                raise ValueError(f'copied DB content differs: {name}')
        result = dict(backup=str(backup), manifestSha256=pin, files=len(copied),
                      bytes=sum(info.st_size for info in copied.values()))
        (stage / 'copy-verified.json').write_text(json.dumps(result, indent=2) + '\n')
        # Reserve the output name exclusively in the same filesystem. POSIX
        # rename can replace our empty directory without exposing partial data.
        destination = Path(tempfile.mkdtemp(dir=parent, prefix='verified-db-'))
        stage.rename(destination)
    return destination


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('backup', type=Path)
    parser.add_argument('manifest_sha256')
    parser.add_argument('output_parent', type=Path)
    parser.add_argument('--min-free-bytes', type=int, required=True)
    args = parser.parse_args()
    print(prepare(args.backup, args.manifest_sha256, args.output_parent, args.min_free_bytes))
