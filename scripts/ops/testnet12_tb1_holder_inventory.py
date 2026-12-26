"""Read-only local inventory for a Testnet12 common-duty Holder.

Can run from stdin on an authenticated custodian. Secret files are only
stat'ed. No keys, archives, leases or journals are created or opened.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import stat

CHANNELS = ("EXEC", "PANEL", "ROLE")
KEYS = ("resident-duty-owner-87.seed", "ready-fee.seed")
COMMON = ("storage.key", "common-signing-87.seed", *(f"common-channel-{p}-87.seed" for p in CHANNELS))
CONFIGS = {"successor-peers.json": 65536, "common-fees.json": 1 << 20,
           "autonomous-operation-policy-v1.json": 1 << 20, "resident-duty-key-policy-v1.json": 65536,
           "managed-court-archives-v1.json": 32768, "initial-role-terms.borsh": 164}
# Only the initial common-duty path is in scope. Existing legacy journals
# require separate recovery and may not be silently taken over by a new seat.
CONFLICTS = ("ready-fees.json", "testnet12-successor-custody", "initial-successor-schedule.borsh")
FLAGS = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK


def private(meta):
    return meta.st_uid == os.geteuid() and not meta.st_mode & 0o077


def describe(directory, name, limit=None):
    try:
        meta = os.stat(name, dir_fd=directory, follow_symlinks=False)
    except FileNotFoundError:
        return "missing"
    if not stat.S_ISREG(meta.st_mode) or not private(meta) or meta.st_nlink != 1:
        return "unsafe"
    if limit is None:
        sizes = (32, 64, 65, 66) if name == KEYS[0] else (32,)
        return "metadataOnly" if meta.st_size in sizes else "wrongSize"
    if not 0 < meta.st_size <= limit or name.endswith(".borsh") and meta.st_size != limit:
        return "wrongSize"
    with os.fdopen(os.open(name, FLAGS, dir_fd=directory), "rb") as file:
        if not os.path.samestat(meta, os.fstat(file.fileno())):
            raise ValueError("changed configuration inode")
        raw = file.read(limit+1)
        after = os.fstat(file.fileno())
        if len(raw) != meta.st_size or meta.st_ctime_ns != after.st_ctime_ns:
            raise ValueError("changed configuration")
    return hashlib.sha256(raw).hexdigest()


def read_at(root):
    if not private(os.fstat(root)):
        raise ValueError("unsafe custody root")
    result = {k: describe(root, k) for k in KEYS}
    configs = {k: describe(root, k, limit) for k, limit in CONFIGS.items()}
    problems = []
    for name in CONFLICTS:
        try:
            os.stat(name, dir_fd=root, follow_symlinks=False)
        except FileNotFoundError:
            continue
        problems.append(name)
    common = os.open("common-87-keys", FLAGS | os.O_DIRECTORY, dir_fd=root)
    try:
        if not private(os.fstat(common)):
            raise ValueError("unsafe common key directory")
        result.update({k: describe(common, k) for k in COMMON})
        configs["public.json"] = describe(common, "public.json", 65536)
    finally:
        os.close(common)
    return dict(schema=1, keys=result, configs=configs, conflicts=problems)


def inventory(path):
    if not path.is_absolute() or path.resolve(strict=True) != path:
        raise ValueError("custody root must be absolute and canonical")
    fd = os.open(path, FLAGS | os.O_DIRECTORY)
    try:
        result = read_at(fd)
        usage = os.fstatvfs(fd)
        if result != read_at(fd) or not os.path.samestat(os.fstat(fd), path.lstat()):
            raise ValueError("custody changed during review")
        return dict(result, freeBytes=usage.f_bavail * usage.f_frsize)
    finally:
        os.close(fd)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(inventory(parser.parse_args().root), sort_keys=True))
