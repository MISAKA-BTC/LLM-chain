"""Read-only file and volume accounting for cold devnet homes and their snapshots."""
import ctypes
import os
from pathlib import Path
import shutil
import stat
import struct
import sys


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
    if 'palw-retention' in path.parts:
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


def measure_tree(root, private_size):
    groups = {}
    seen = set()

    def fail(error):
        raise error

    for directory, _, files in os.walk(root, followlinks=False, onerror=fail):
        for name in files:
            path = Path(directory) / name
            metadata = path.lstat()
            if not stat.S_ISREG(metadata.st_mode):
                continue
            inode = metadata.st_dev, metadata.st_ino
            if metadata.st_nlink > 1:
                if inode in seen:
                    continue
                seen.add(inode)
            key = category(path.relative_to(root))
            group = groups.setdefault(key, dict(files=0, logicalBytes=0, allocatedBytes=0, filePrivateBytes=0))
            group['files'] += 1
            group['logicalBytes'] += metadata.st_size
            group['allocatedBytes'] += metadata.st_blocks * 512
            if group['filePrivateBytes'] is not None:
                private = private_size(path)
                group['filePrivateBytes'] = None if private is None else group['filePrivateBytes'] + private
    return groups


def storage_report(home):
    if not home.is_dir():
        raise ValueError('storage requires an existing home')
    read_private = private_extent_reader()
    store = home.parent / ('.' + home.name + '.snapshots')
    generations = {}
    if store.exists():
        for path in sorted(store.iterdir()):
            if path.is_dir() and not path.is_symlink():
                generations[path.name] = measure_tree(path, read_private)
    return dict(home=str(home), current=measure_tree(home, read_private), snapshots=generations,
                volumeFreeBytes=shutil.disk_usage(home).free)
