"""Relay public TB1KPF01 requests and TB1KEY02 replies across two local mounts.

Point --worker-root and --owner-root at the dedicated public exchange/
directories only. Both native endpoints must verify the policy, action,
selected duty, keys, deadlines and signatures before signing or using a
packet. This relay checks framing and correspondence only. It never opens
custody, signs, submits transactions, connects to a host or removes records.
Mounts must support durable writes and atomic exclusive rename.
"""
import argparse
from contextlib import contextmanager
import ctypes
from hashlib import sha3_512
import json
import os
from pathlib import Path
import re
import secrets
import stat
import sys
import time


KEY, SIG = 2592, 4627
KEY_START = 8 + 3*64 + 68 + 1
BODY_END = KEY_START + KEY + 3*64
POSSESSION_END = BODY_END + SIG
REQUEST_BYTES = POSSESSION_END + 3*(KEY + SIG)
PACKET_BYTES = REQUEST_BYTES + SIG
MAX_ACTIONS = 255  # maximum_bindings <= maximum_successor_generations < 256
ID = re.compile(r"[0-9a-f]{128}")
FLAGS = os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


@contextmanager
def exchange(path):
    path = Path(path)
    require(path.anchor == "/" and ".." not in path.parts and path.name == "exchange",
            "specify an absolute public exchange/ directory")
    fd = os.open("/", FLAGS | os.O_DIRECTORY)
    try:
        for part in path.parts[1:]:
            child = os.open(part, FLAGS | os.O_DIRECTORY, dir_fd=fd)
            os.close(fd)
            fd = child
        yield fd
    finally:
        os.close(fd)


def read(root, name, size):
    try:
        before = os.stat(name, dir_fd=root, follow_symlinks=False)
    except FileNotFoundError:
        return None
    require(stat.S_ISREG(before.st_mode) and before.st_nlink == 1 and before.st_size == size,
            "unsafe exchange file or incorrect byte length")
    with os.fdopen(os.open(name, FLAGS, dir_fd=root), "rb") as stream:
        opened = os.fstat(stream.fileno())
        require(os.path.samestat(before, opened) and opened.st_nlink == 1 and opened.st_size == size,
                "exchange file replaced before read")
        data = stream.read(size+1)
        after = os.stat(name, dir_fd=root, follow_symlinks=False)
        require(len(data) == size and after.st_nlink == 1 and os.path.samestat(before, after)
                and before.st_ctime_ns == after.st_ctime_ns and before.st_mtime_ns == after.st_mtime_ns,
                "exchange file changed during read")
        return data


def actions(root):
    found = set()
    policy = False
    with os.scandir(root) as entries:
        for count, entry in enumerate(entries, 1):
            require(count <= 2*MAX_ACTIONS + 16, "exchange directory exceeds scan limit")
            if entry.name == "policy-id":
                policy = True
                continue
            action, _, suffix = entry.name.rpartition(".")
            if suffix.lower() in ("request", "packet"):
                require(ID.fullmatch(action) and suffix in ("request", "packet"), "noncanonical duty action")
                found.add(action)
    require(policy, "missing canonical policy-id")
    return found


def check_request(request):
    # CommonDutyKeyBinding, worker possession, then EXEC/PANEL/ROLE rows.
    require(request is not None and len(request) == REQUEST_BYTES and request[:8] == b"TB1KPF01"
            and request[KEY_START-1] < 4, "missing or invalid TB1KPF01 request")
    signing = request[KEY_START:KEY_START+KEY]
    keys = [request[i:i+KEY] for i in range(POSSESSION_END, REQUEST_BYTES, KEY+SIG)]
    commitments = b"".join(sha3_512(b"MISAKA/TB1/common-role/channel-key/v2"+key).digest() for key in keys)
    require(len(set([signing, *keys])) == 4 and bytes(KEY) not in [signing, *keys]
            and request[KEY_START+KEY:BODY_END] == commitments, "different or reused TB1 channel keys")


def check_packet(request, packet):
    # matches_key02_request in misaka/palw/remote. Only the tag and the
    # inserted owner signature differ from the retained request.
    require(len(packet) == PACKET_BYTES and packet[:8] == b"TB1KEY02"
            and packet[8:POSSESSION_END] == request[8:POSSESSION_END]
            and packet[POSSESSION_END+SIG:] == request[POSSESSION_END:],
            "TB1KEY02 differs from the worker request")


def rename_new(root, temporary, name):
    # A link/unlink pair could leave two links to a packet after a crash.
    libc = ctypes.CDLL(None, use_errno=True)
    if sys.platform == "darwin":
        rename, flag = getattr(libc, "renameatx_np", None), 4  # RENAME_EXCL
    elif sys.platform == "linux":
        rename, flag = getattr(libc, "renameat2", None), 1  # RENAME_NOREPLACE
    else:
        raise ValueError("exclusive rename unavailable on this platform")
    require(rename is not None, "exclusive rename unavailable on this platform")
    rename.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_char_p, ctypes.c_uint]
    if rename(root, os.fsencode(temporary), root, os.fsencode(name), flag):
        code = ctypes.get_errno()
        raise OSError(code, os.strerror(code))


def publish(root, name, data, recheck):
    temporary = ".duty-"+secrets.token_hex(16)
    fd = os.open(temporary, os.O_CREAT | os.O_EXCL | os.O_WRONLY | os.O_NOFOLLOW, 0o600, dir_fd=root)
    installed = False
    try:
        with os.fdopen(fd, "wb") as stream:
            stream.write(data)
            stream.flush()
            os.fsync(fd)
            recheck()
            meta = os.stat(temporary, dir_fd=root, follow_symlinks=False)
            require(os.path.samestat(meta, os.fstat(fd)) and meta.st_nlink == 1 and meta.st_size == len(data),
                    "temporary exchange file replaced")
            try:
                rename_new(root, temporary, name)
                installed = True
            except FileExistsError:
                pass
    finally:
        if not installed:
            os.unlink(temporary, dir_fd=root)
    os.fsync(root)
    require(read(root, name, len(data)) == data, "conflicting public duty record")
    return installed


def inspect(worker, owner, action):
    request, packet = action+".request", action+".packet"
    proof = read(worker, request, REQUEST_BYTES)
    check_request(proof)
    received = read(owner, request, REQUEST_BYTES)
    require(received is None or received == proof, "owner request differs from worker")
    reply = read(owner, packet, PACKET_BYTES)
    returned = read(worker, packet, PACKET_BYTES)
    if reply is not None:
        check_packet(proof, reply)
    require(returned is None or returned == reply, "worker packet differs from owner")
    return proof, received, reply, returned


def relay_once(worker_root, owner_root, policy_id, max_actions=MAX_ACTIONS):
    require(ID.fullmatch(policy_id) and int(policy_id, 16), "expected a full lowercase policy ID")
    require(type(max_actions) is int and 1 <= max_actions <= MAX_ACTIONS, "invalid action limit")
    policy = bytes.fromhex(policy_id)
    with exchange(worker_root) as worker, exchange(owner_root) as owner:
        require(not os.path.samestat(os.fstat(worker), os.fstat(owner)), "exchange roots must be distinct")

        def pins():
            for path, root in ((worker_root, worker), (owner_root, owner)):
                with exchange(path) as current:
                    require(os.path.samestat(os.fstat(current), os.fstat(root)), "exchange mount changed")
                require(read(root, "policy-id", 64) == policy, "missing or different duty policy ID")

        roster = actions(worker) | actions(owner)
        pins()
        require(len(roster) <= max_actions, "too many duty actions")
        # Validate the entire bounded set before forwarding any member.
        records = {action: inspect(worker, owner, action) for action in sorted(roster)}
        requests = packets = pending = 0
        for action, original in records.items():
            def recheck():
                pins()
                # A concurrent relay may have published identical bytes, or
                # the owner may already have produced the matching reply.
                current = inspect(worker, owner, action)
                require(all(before is None or before == after for before, after in zip(original, current)),
                        "duty records changed before transfer")

            proof, received, reply, returned = original
            if received is None:
                requests += publish(owner, action+".request", proof, recheck)
                original = (proof, proof, reply, returned)
            if reply is None:
                pending += 1
            elif returned is None:
                packets += publish(worker, action+".packet", reply, recheck)
        pins()
        return dict(actions=len(roster), requestsCopied=requests, packetsCopied=packets, waitingForOwner=pending,
                    nativeVerificationRequired=True, signingAuthorized=False)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--worker-root", type=Path, required=True)
    parser.add_argument("--owner-root", type=Path, required=True)
    parser.add_argument("--policy-id", required=True, help="128 lowercase hex digits matching both raw policy-id files")
    parser.add_argument("--max-actions", type=int, default=MAX_ACTIONS)
    parser.add_argument("--watch", action="store_true", help="repeat every second until stopped or a check fails")
    args = parser.parse_args()
    previous = None
    while True:
        try:
            result = relay_once(args.worker_root, args.owner_root, args.policy_id, args.max_actions)
        except (OSError, ValueError) as exc:
            parser.error(str(exc))
        if result != previous:
            print(json.dumps(result, sort_keys=True), flush=True)
            previous = result
        if not args.watch:
            break
        time.sleep(1)


if __name__ == "__main__":
    main()
