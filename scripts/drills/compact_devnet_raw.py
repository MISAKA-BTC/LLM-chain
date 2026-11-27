"""Release allocated zero ranges in a sealed macOS devnet raw image without changing guest bytes."""
import argparse
import errno
import fcntl
import json
import os
from pathlib import Path
import shutil
import stat
import struct
import subprocess
import sys
import time


def compact(path, apply=False):
    if sys.platform != 'darwin':
        raise ValueError('requires macOS F_PUNCHHOLE')
    if path.suffix != '.raw':
        raise ValueError('expected a sealed .raw image')
    if apply:
        opened = subprocess.run(['/usr/sbin/lsof', '-t', str(path.resolve(strict=True))], capture_output=True)
        if opened.returncode != 1 or opened.stdout or opened.stderr:
            raise ValueError('cannot confirm image is unused')
    mode = os.O_RDWR if apply else os.O_RDONLY
    with os.fdopen(os.open(path, mode | os.O_NOFOLLOW | os.O_NONBLOCK), 'r+b' if apply else 'rb', buffering=0) as image:
        fd = image.fileno()
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        before = os.fstat(fd)
        if not stat.S_ISREG(before.st_mode) or before.st_nlink != 1:
            raise ValueError('expected a single regular image')
        start_free = shutil.disk_usage(path.parent).free
        # Avoid retaining a whole image in the host's file cache.
        fcntl.fcntl(fd, 48, 1)  # F_NOCACHE
        page = max(65536, os.statvfs(path.parent).f_bsize)
        zeros = bytes(page)
        offset = released = 0
        start = time.monotonic()
        while offset < before.st_size:
            try:
                data = os.lseek(fd, offset, os.SEEK_DATA)
            except OSError as error:
                if error.errno == errno.ENXIO:
                    break
                raise
            end = os.lseek(fd, data, os.SEEK_HOLE)
            if not data < end <= before.st_size:
                raise ValueError('invalid allocated extent')
            pos = (data + page - 1) // page * page
            while pos + page <= end:
                size = min(4 << 20, (end - pos) // page * page)
                chunk = os.pread(fd, size, pos)
                if len(chunk) != size:
                    raise ValueError('short image read')
                run = None
                for i in range(0, size + page, page):
                    if i < size and chunk[i:i+page] == zeros:
                        if run is None:
                            run = i
                    elif run is not None:
                        length = i - run
                        if apply:
                            fcntl.fcntl(fd, 99, struct.pack('=IIqq', 0, 0, pos + run, length))
                            if os.pread(fd, length, pos + run) != bytes(length):
                                raise ValueError('punched range changed guest bytes')
                        released += length
                        run = None
                pos += size
            offset = end
        if apply and released:
            os.fsync(fd)
        after = os.fstat(fd)
        if after.st_size != before.st_size or not os.path.samestat(after, path.lstat()):
            raise ValueError('image changed during compaction')
        return dict(path=str(path), applied=apply, logicalBytes=after.st_size, verifiedZeroBytes=released,
                    allocatedBefore=before.st_blocks*512, allocatedAfter=after.st_blocks*512,
                    freeBefore=start_free, freeAfter=shutil.disk_usage(path.parent).free,
                    seconds=round(time.monotonic()-start, 2))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--apply', action='store_true', help='punch verified all-zero ranges in an offline sealed image')
    parser.add_argument('image', type=Path, nargs='+')
    args = parser.parse_args()
    for path in args.image:
        print(json.dumps(compact(path, args.apply)), flush=True)
