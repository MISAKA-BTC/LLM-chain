"""Bounded reads below an operator-selected, stopped local drill directory."""
from contextlib import ExitStack
import os
from pathlib import Path
import stat

from protected_claim_observation import require


def read_public(home, relative, limit):
    path = Path(relative)
    require(path.parts and not path.is_absolute() and ".." not in path.parts, "invalid archive member")
    with ExitStack() as stack:
        def directory(name, parent=None):
            fd = os.open(name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=parent)
            stack.callback(os.close, fd)
            return fd

        parent = directory(home)
        for part in path.parts[:-1]:
            parent = directory(part, parent)
        before = os.stat(path.name, dir_fd=parent, follow_symlinks=False)
        require(stat.S_ISREG(before.st_mode) and before.st_nlink == 1 and before.st_size <= limit,
                "expected bounded, unlinked regular archive member")
        fd = os.open(path.name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=parent)
        with os.fdopen(fd, "rb") as stream:
            current = os.fstat(fd)
            require(os.path.samestat(before, current) and current.st_nlink == 1,
                    "archive member changed before opening")
            data = stream.read(limit+1)
            after = os.fstat(fd)
            require(len(data) == before.st_size == after.st_size and before.st_mtime_ns == after.st_mtime_ns
                    and after.st_nlink == 1, "archive member changed while reading")
            return data
