"""Read-only file and volume accounting for cold devnet homes and their snapshots."""
import ctypes
from dataclasses import dataclass
import os
from pathlib import Path
import re
import shutil
import stat
import struct
import sys
from typing import Optional


def private_extent_reader():
    """Darwin getattrlist returns APFS file-private bytes, excluding cloned extents."""
    if sys.platform != 'darwin':
        return lambda path: None
    library = ctypes.CDLL(None)
    getattrlist = library.getattrlist
    getattrlist.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_void_p, ctypes.c_size_t, ctypes.c_ulong]
    getattrlist.restype = ctypes.c_int
    # sys/attr.h: request the returned attribute bitmap and CMNEXT_PRIVATESIZE.
    attrs = struct.pack('=HH5I', 5, 0, 0x80000000, 0, 0, 0, 8)
    result = ctypes.create_string_buffer(32)

    def read(path):
        if getattrlist(os.fsencode(path), attrs, result, len(result), 0x21):
            return None
        length, _, _, _, _, returned, private = struct.unpack('=I5Iq', result.raw)
        return private if length == len(result) and returned & 8 and private >= 0 else None
    return read


def category(path):
    if re.fullmatch(r'[0-9a-f]{128}\.end', path.name):
        return 'qf1EndDisclosure'
    if 'palw-retention' in path.parts or 'palw-panel' in path.parts:
        return 'retainedMaterial'
    if 'datadir' in path.parts:
        if path.suffix == '.log' and path.stem.isdecimal():
            return 'wal'
        if 'utxoindex' in path.parts:
            return 'utxoIndex'
        if 'consensus' in path.parts:
            if path.suffix == '.sst':
                return 'consensusSst'
            if path.suffix == '.blob':
                return 'consensusBlob'
        return 'otherDbFiles'
    if 'logs' in path.parts or path.suffix == '.log':
        return 'logs'
    return 'other'


def add_private(group, field, value):
    if group[field] is not None:
        group[field] = None if value is None else group[field] + value


def empty_usage():
    return dict(files=0, logicalBytes=0, allocatedBytes=0, filePrivateBytes=0, scopePrivateBytes=0, externallyLinkedFiles=0)


@dataclass
class LinkedFile:
    seen: int
    total: int
    group: dict
    private: Optional[int]


class StorageScope:
    """Charge an inode once. Its file-private extents belong to this scope only if all links are here."""

    def __init__(self):
        self.groups = {}
        self.links = {}

    def count(self, key, metadata, inode, private):
        if inode in self.links:
            self.links[inode].seen += 1
            return
        if key not in self.groups:
            self.groups[key] = empty_usage()
        group = self.groups[key]
        group['files'] += 1
        group['logicalBytes'] += metadata.st_size
        group['allocatedBytes'] += metadata.st_blocks * 512
        add_private(group, 'filePrivateBytes', private)
        if metadata.st_nlink > 1:
            self.links[inode] = LinkedFile(1, metadata.st_nlink, group, private)
        else:
            add_private(group, 'scopePrivateBytes', private)

    def finish(self):
        for link in self.links.values():
            if link.seen == link.total:
                add_private(link.group, 'scopePrivateBytes', link.private)
            else:
                link.group['externallyLinkedFiles'] += 1
        return self.groups


def count_file(scope, combined, path, key, private_size):
    metadata = path.lstat()
    if not stat.S_ISREG(metadata.st_mode):
        return
    inode = metadata.st_dev, metadata.st_ino
    prior = combined.links.get(inode) if combined is not None else None
    private = prior.private if prior else private_size(path)
    scope.count(key, metadata, inode, private)
    if combined is not None:
        combined.count('total', metadata, inode, private)


def measure_tree(root, private_size, combined):
    scope = StorageScope()

    def fail(error):
        raise error

    for directory, _, files in os.walk(root, followlinks=False, onerror=fail):
        for name in files:
            path = Path(directory) / name
            count_file(scope, combined, path, category(path.relative_to(root)), private_size)
    return scope.finish()


def storage_report(home, holder_dirs=()):
    home = home.resolve()
    if not home.is_dir():
        raise ValueError('storage requires an existing home')
    read_private = private_extent_reader()
    store = home.parent / ('.' + home.name + '.snapshots')
    combined = StorageScope()
    current = measure_tree(home, read_private, combined)
    generations = {}
    covered = [home]
    if store.exists():
        for path in sorted(store.iterdir()):
            if path.is_dir() and not path.is_symlink():
                covered.append(path)
                generations[path.name] = measure_tree(path, read_private, combined)
    disclosures = {}
    for root in sorted({path.resolve(strict=True) for path in holder_dirs}):
        scope = StorageScope()
        # Only immediate Original disclosures are part of this optional scope.
        # Nested holders already contribute their directory entries to the union.
        union = None if any(root == path or path in root.parents for path in covered) else combined
        for path in root.iterdir():
            if category(Path(path.name)) == 'qf1EndDisclosure':
                count_file(scope, union, path, 'qf1EndDisclosure', read_private)
        disclosures[str(root)] = scope.finish().get('qf1EndDisclosure', empty_usage())
    return dict(holderEndDisclosures=disclosures, home=str(home), current=current, snapshots=generations, uniqueFiles=combined.finish().get('total', empty_usage()),
                volumeFreeBytes=shutil.disk_usage(home).free)
