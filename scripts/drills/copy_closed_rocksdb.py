"""Make an isolated writable fixture DB from a sealed source, without opening RocksDB."""
from contextlib import nullcontext
import os
from pathlib import Path
import shutil
import stat
import sys


def copy_closed_db(source, destination, reserve=512 << 20):
    source = source.resolve(strict=True)
    destination = destination.parent.resolve(strict=True) / destination.name
    if destination == source or source in destination.parents:
        raise ValueError('scratch DB must be outside the retained source')
    lock = source / 'LOCK'
    if not stat.S_ISREG((source / 'CURRENT').lstat().st_mode):
        raise ValueError('expected a RocksDB manifest pointer')
    if os.name == 'posix':
        import fcntl
        from palw_devnet_snapshot import copy_regular_file

    def copy_file(path, target):
        if os.name == 'posix':
            copy_regular_file(path, target, reserve)
        else:
            if shutil.disk_usage(target.parent).free < reserve + path.stat().st_size:
                raise ValueError('insufficient free space for scratch DB')
            shutil.copyfile(path, target)
        if not target.stat().st_mode & stat.S_IWUSR:
            target.chmod(target.stat().st_mode | stat.S_IWUSR)

    def copy_entries(directory, scratch):
        for path in directory.iterdir():
            # POSIX drops process record locks on *any* close of this inode.
            if path == lock or path == source / 'source-fixture-input-v1':
                continue
            target = scratch / path.name
            info = path.lstat()
            if lock_info and os.path.samestat(info, lock_info):
                raise ValueError(f'unexpected alias of DB lock: {path}')
            mode = info.st_mode
            if stat.S_ISREG(mode):
                copy_file(path, target)
            elif stat.S_ISDIR(mode):
                target.mkdir()
                copy_entries(path, target)
            else:
                raise ValueError(f'unsupported sealed DB entry: {path}')

    # RocksDB uses F_SETLK on POSIX and an exclusive, no-sharing open on Windows.
    # Run this copier in a separate process from any RocksDB instance.
    try:
        if not stat.S_ISREG(lock.lstat().st_mode):
            raise ValueError('unexpected RocksDB lock file type')
        handle = lock.open('rb')
    except FileNotFoundError:
        # An unopened RocksDB checkpoint has no LOCK. Its first writer creates
        # a persistent LOCK before changing the database.
        handle = nullcontext()
    with handle as guard:
        lock_info = os.fstat(guard.fileno()) if guard else None
        if guard and os.name == 'posix':
            fcntl.lockf(guard, fcntl.LOCK_SH | fcntl.LOCK_NB)
        destination.mkdir(mode=0o700)
        try:
            copy_entries(source, destination)
            if guard:
                if not os.path.samestat(lock_info, lock.lstat()):
                    raise ValueError('RocksDB lock replaced during copy')
            elif os.path.lexists(lock):
                raise ValueError('RocksDB opened during checkpoint copy')
            if shutil.disk_usage(destination).free < reserve:
                raise ValueError('insufficient free space after copying scratch DB')
        except BaseException:
            shutil.rmtree(destination)
            raise


if __name__ == '__main__':
    copy_closed_db(Path(sys.argv[1]), Path(sys.argv[2]))
