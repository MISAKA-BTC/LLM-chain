"""One isolated supervisor's file inventory. Cache paths only, never check results."""
import os
import stat


def stamp(s):
    return s.st_dev, s.st_ino, s.st_nlink, s.st_uid, s.st_mode, s.st_size, s.st_mtime_ns, s.st_ctime_ns


def directories(paths):
    # Reject redirection even if it resolves back to the same file or directory.
    for path in paths:
        info = os.lstat(path)
        if not stat.S_ISDIR(info.st_mode):
            raise ValueError('redirected parent directory')
        yield info.st_dev, info.st_ino


class Inventory:
    """The caller verifies file contents and captures the expected stamps first."""
    def __init__(self, pins):
        groups = {}
        for path, identity in pins.items():
            if not path.is_absolute() or path.anchor != '/' or '..' in path.parts or not path.name:
                raise ValueError('noncanonical supervisor path')
            groups.setdefault(path.parent, []).append((path.name, identity))
        if not groups:
            raise ValueError('empty supervisor inventory')
        order = dict.fromkeys(str(p) for parent in groups for p in (*reversed(parent.parents), parent))
        self.paths = tuple(order)
        self.identity = tuple(directories(self.paths))
        self.groups = tuple((str(p), self.identity[self.paths.index(str(p))], tuple(items))
                            for p, items in groups.items())

    def verify(self):
        if tuple(directories(self.paths)) != self.identity:
            raise ValueError('supervisor ancestry changed')
        for parent, expected, items in self.groups:
            fd = os.open(parent, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
            try:
                opened = os.fstat(fd)
                if (opened.st_dev, opened.st_ino) != expected:
                    raise ValueError('changed open directory')
                for name, identity in items:
                    info = os.stat(name, dir_fd=fd, follow_symlinks=False)
                    if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or stamp(info) != identity:
                        raise ValueError('changed pinned file')
                if not os.path.samestat(opened, os.lstat(parent)):
                    raise ValueError('replaced open directory')
            finally:
                os.close(fd)
        if tuple(directories(self.paths)) != self.identity:
            raise ValueError('supervisor ancestry changed during check')
