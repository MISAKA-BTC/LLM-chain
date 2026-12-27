"""Offline public-key match for four original paid Devnet predecessor seats.

Run on stopped, operator-selected lab directories only. Default to the fresh
checkpoint itself. A resumed trial requires --original, never copied seats.
No approval, proof of possession, journal recovery, or live eligibility.
"""
import argparse
from contextlib import ExitStack
import hashlib
import json
import os
from pathlib import Path
import stat

from mac_paid_devnet_genesis import _derive_public_key, check_genesis_openssl
from paid_archive_file import read_public
from paid_devnet_archival_readback import readback, verify_phase
from paid_native_pq_history import interrupted_history
from paid_predecessor_preflight import assess, layout
from protected_claim_observation import require


def original_source(home, original, snapshot, manifest):
    """Bind an external directory to the exact prefix already verified on readback."""
    prefix = snapshot.get("isolatedNativeCrossing", {}).get("interruptedPrefix")
    if original is None:
        require(prefix is None, "resumed trial requires the original interrupted directory")
        return home
    require(isinstance(prefix, dict) and not original.samefile(home), "expected a resumed checkpoint")
    seen = set()
    for index in range(1, 5):
        require(layout(home, index, seen) == "missing-seat"
                and not os.path.lexists(home / f"node-{index}/keys/tb1-predecessor"),
                "unexpected local or mixed predecessor custody")
    for name, limit in (("inspection.json", 1 << 20), ("paid-genesis-short-court.borsh", 99814),
                        ("predecessor-plan.json", 32768), ("paid-native-pq.json", 65536)):
        require(read_public(original, name, limit) == read_public(home, name, limit),
                "different public trial material")
    history = interrupted_history(original, manifest, verify_phase)
    require({k: v for k, v in history.items() if k not in ("terminal", "checkpoint")} == prefix,
            "original history differs from resumed prefix")
    return original


def directory(stack, name, parent=None):
    fd = os.open(name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=parent)
    stack.callback(os.close, fd)
    meta = os.fstat(fd)
    require(meta.st_uid == os.geteuid() and not meta.st_mode & 0o077, "expected isolated local custody")
    return fd


def seat_public(root, index, seen, executable):
    """Use pinned directory descriptors. Never create or repair a missing seed."""
    with ExitStack() as stack:
        node = directory(stack, f"node-{index}", root)
        keys = directory(stack, "keys", node)
        require("predecessor.seed" not in os.listdir(keys), "mixed predecessor custody")
        seat = directory(stack, "tb1-predecessor", keys)
        require(not any(p == "committee-seat.json" or p.endswith(".secret.json") for p in os.listdir(seat)),
                "ambiguous seat")

        def check(meta):
            require(stat.S_ISREG(meta.st_mode) and meta.st_uid == os.geteuid() and meta.st_nlink == 1
                    and not meta.st_mode & 0o077 and meta.st_size == 32, "invalid seat file")
            return meta.st_dev, meta.st_ino, meta.st_mtime_ns, meta.st_ctime_ns

        before = check(os.stat("signing.seed", dir_fd=seat, follow_symlinks=False))
        require(before[:2] not in seen, "reused seat")
        seen.add(before[:2])
        fd = os.open("signing.seed", os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=seat)
        with os.fdopen(fd, "rb") as stream:
            require(check(os.fstat(fd)) == before, "seat changed before opening")
            seed = stream.read(33)
            require(len(seed) == 32 and check(os.fstat(fd)) == before, "seat changed during read")
            public = _derive_public_key(executable, seed)
            require(check(os.stat("signing.seed", dir_fd=seat, follow_symlinks=False)) == before,
                    "seat changed during derivation")
            return public


def match_seats(source, plan):
    raw = bytes.fromhex(plan["planBorshHex"])
    require(len(raw) == 10520, "expected short-Court predecessor plan")
    expected = [raw[64 + i * 2592:64 + (i + 1) * 2592] for i in range(4)]
    require(len(set(expected)) == 4, "duplicate predecessor public key")
    executable = check_genesis_openssl()
    seen = set()
    with ExitStack() as stack:
        root = directory(stack, source)
        for index, key in enumerate(expected, 1):
            require(seat_public(root, index, seen, executable) == key, f"wrong predecessor at seat {index}")
    return [hashlib.sha256(key).hexdigest() for key in expected]


def verify(home, original=None):
    snapshot = readback(home)
    manifest = json.loads(read_public(home, "inspection.json", 1 << 20))["manifest"]
    plan = json.loads(read_public(home, "predecessor-plan.json", 32768))
    genesis = read_public(home, "paid-genesis-short-court.borsh", 99814)
    source = original_source(home, original, snapshot, manifest)
    result = assess(source, snapshot, manifest, plan, genesis)
    result.update(originalInterruptedPrefix=original is not None, publicKeysMatched=False)
    if result["status"] == "LIVE_CHECKS_REQUIRED":
        result["seatPublicKeySha256"] = match_seats(source, plan)
        result["publicKeysMatched"] = True
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--original", type=Path, help="original stopped interrupted trial, for resumed copies only")
    args = parser.parse_args()
    report = verify(args.directory, args.original)
    print(json.dumps(report, indent=2))
    raise SystemExit(0 if report["publicKeysMatched"] else 2)
