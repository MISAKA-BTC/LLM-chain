"""Read-only first-start check for the two halves of a public v3 duty.

Run inventory separately at each authenticated custodian. Only public mode
pins and the public policy are hashed. Secret files are stat'ed, never opened.
The caller binds the two observations to the correct seat and supplies the
ID and exact document hash from the native-verified v3 authority review.
This is not evidence of a running relay, a key match or permission to sign.
"""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import stat

import testnet12_tb1_holder_inventory as local

POLICY = "resident-duty-key-policy-v1.json"
AUTHORITY = "resident-duty-key-authority-v1"
OWNER, PAYER = local.KEYS
DIRECTORY = local.FLAGS | os.O_DIRECTORY


def _require(ok, reason):
    if not ok:
        raise ValueError(reason)


def _missing(root, name):
    try:
        os.stat(name, dir_fd=root, follow_symlinks=False)
    except FileNotFoundError:
        return True
    return False


def _unique(items):
    result = {}
    for k, v in items:
        _require(k not in result, "duplicate document field")
        result[k] = v
    return result


def _document(root, name, limit):
    # Only public JSON is accepted. Match the same inode, ownership,
    # bounded byte count and modification state across the read.
    before = os.stat(name, dir_fd=root, follow_symlinks=False)
    _require(stat.S_ISREG(before.st_mode) and before.st_nlink == 1
             and (root is None or local.private(before))
             and 0 < before.st_size <= limit, "unsafe public document")
    with os.fdopen(os.open(name, local.FLAGS, dir_fd=root), "rb") as stream:
        _require(os.path.samestat(before, os.fstat(stream.fileno())), "replaced document")
        raw = stream.read(limit + 1)
        after = os.stat(name, dir_fd=root, follow_symlinks=False)
        _require(len(raw) == before.st_size and os.path.samestat(before, after)
                 and before.st_ctime_ns == after.st_ctime_ns, "changed document")
    doc = json.loads(raw.decode("utf-8"), object_pairs_hook=_unique)
    _require(isinstance(doc, dict), "expected public object")
    return doc, sha256(raw).hexdigest()


def _child(root, name):
    fd = os.open(name, DIRECTORY, dir_fd=root)
    if not local.private(os.fstat(fd)) or os.path.samestat(os.fstat(fd), os.fstat(root)):
        os.close(fd)
        raise ValueError("unsafe or aliased custody subdirectory")
    return fd


def _pin(root, name):
    digest = local.describe(root, name, 64)
    _require(re.fullmatch("[0-9a-f]{64}", digest) and digest != sha256(bytes(64)).hexdigest()
             and os.stat(name, dir_fd=root, follow_symlinks=False).st_size == 64,
             "missing or invalid binary duty pin")
    return digest


def _snapshot(root, role):
    _require(local.private(os.fstat(root)), "unsafe custody root")
    # No takeover of an interrupted intent, local binding or prior relay.
    with os.scandir(root) as entries:
        for item in entries:
            if item.name.startswith(("resident-duty-key-", "common-role-keys-")):
                _require(item.name in (POLICY, AUTHORITY), "reconcile prior duty journal")
    if role == "worker":
        _require(_missing(root, OWNER) and _missing(root, "owner-mode"),
                 "owner material at worker")
        _require(local.describe(root, PAYER) == "metadataOnly", "missing or unsafe fee metadata")
        keys = _child(root, "common-87-keys")
        try:
            _require(all(local.describe(keys, name) == "metadataOnly" for name in local.COMMON)
                     and _missing(keys, OWNER), "incomplete or conflicting operational key metadata")
        finally:
            os.close(keys)
    else:
        _require(all(_missing(root, name) for name in
                     ("worker-mode", "common-87-keys", PAYER, *local.COMMON)), "worker material at owner")
        _require(local.describe(root, OWNER) == "metadataOnly", "missing or unsafe owner metadata")
    inspected = local.describe(root, POLICY, local.CONFIGS[POLICY])
    _require(re.fullmatch("[0-9a-f]{64}", inspected), "unsafe duty policy")
    policy, digest = _document(root, POLICY, local.CONFIGS[POLICY])
    terms = policy.get("terms")
    _require(inspected == digest
             and isinstance(terms, dict) and type(terms.get("version")) is int
             and terms["version"] == 3, "expected private copy of the public v3 policy")
    mode = _pin(root, role + "-mode")
    saved = local.describe(root, AUTHORITY, 64)
    _require(saved in ("missing", mode), "different retained authority")
    channel = _child(root, "exchange")
    try:
        with os.scandir(channel) as entries:
            _require(all(item.name == "policy-id" for item in entries), "reconcile prior exchange")
        exchange = _pin(channel, "policy-id")
        _require(exchange == mode, "exchange and mode disagree")
    finally:
        os.close(channel)
    return dict(schema=1, role=role, version=3, modeSha256=mode, exchangeSha256=exchange,
                policySha256=digest, retainedAuthoritySha256=saved, freshExchange=True,
                keyMetadataOnly=True, signingAuthorized=False)


def inventory(root, role):
    """Worker Holder root or dedicated resident-duty-owner/ root; no mounts shared."""
    root = Path(root)
    _require(role in ("worker", "owner") and root.is_absolute() and root.resolve(strict=True) == root
             and (root.name == "resident-duty-owner") == (role == "owner"), "incorrect custody path or role")
    fd = os.open(root, DIRECTORY)
    try:
        first = _snapshot(fd, role)
        _require(first == _snapshot(fd, role) and os.path.samestat(os.fstat(fd), root.lstat())
                 and root.resolve(strict=True) == root, "custody changed during inspection")
        return first
    finally:
        os.close(fd)


def review(worker, owner, *, policy_id, policy_sha256):
    """Compare both snapshots with external authority pins, not just one another."""
    for value, width in ((policy_id, 128), (policy_sha256, 64)):
        _require(isinstance(value, str) and re.fullmatch(r"[0-9a-f]{%d}" % width, value)
                 and int(value, 16), "invalid authority pin")
    pin = sha256(bytes.fromhex(policy_id)).hexdigest()
    for role, sample in (("worker", worker), ("owner", owner)):
        _require(isinstance(sample, dict), "missing custody observation")
        saved = sample.get("retainedAuthoritySha256")
        expected = dict(schema=1, role=role, version=3, modeSha256=pin, exchangeSha256=pin,
                        policySha256=policy_sha256, retainedAuthoritySha256=saved, freshExchange=True,
                        keyMetadataOnly=True, signingAuthorized=False)
        _require(saved in ("missing", pin) and expected.keys() == sample.keys()
                 and all(type(sample[k]) is type(v) and sample[k] == v for k, v in expected.items()),
                 "different or incomplete " + role + " layout")
    return dict(splitCustodyLayoutVerified=True, dutyAuthorityId=policy_id, policySha256=policy_sha256,
                relayVerified=False, localKeysVerified=False, authorityDocumentsChecked=False,
                nativeAdmissionConfirmed=False, signingAuthorized=False, paymentAuthorized=False)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    local_check = sub.add_parser("inventory")
    local_check.add_argument("role", choices=("owner", "worker"))
    local_check.add_argument("root", type=Path)
    pair = sub.add_parser("review")
    pair.add_argument("worker", type=Path)
    pair.add_argument("owner", type=Path)
    pair.add_argument("--policy-id", required=True)
    pair.add_argument("--policy-sha256", required=True)
    args = parser.parse_args(argv)
    if args.command == "inventory":
        result = inventory(args.root, args.role)
    else:
        _require(all(p.suffix == ".json" for p in (args.worker, args.owner)), "expected public inventory JSON")
        result = review(_document(None, args.worker, 4096)[0], _document(None, args.owner, 4096)[0],
                        policy_id=args.policy_id, policy_sha256=args.policy_sha256)
    print(json.dumps(result, sort_keys=True))


if __name__ == "__main__":
    main()
