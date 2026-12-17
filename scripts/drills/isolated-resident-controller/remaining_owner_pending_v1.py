"""Bounded native mempool propagation and operation locks for the remaining three owners."""
from contextlib import ExitStack, contextmanager
import fcntl
import shutil
import time


@contextmanager
def normal_operation_locks(evidence):
    root = evidence.parent
    paths = [root/"mac-devnet-2b67d21d6/target/.palw-native-validation.lock",
             root/"t12-candidate-88501446/rdc-p2-live-blue3710/r13-operations/fleet.lock"]
    with ExitStack() as stack:
        for path in paths:
            handle = stack.enter_context(path.open("r"))
            fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        if shutil.disk_usage(evidence).free < 24719239750:
            raise RuntimeError("preserved native disk floor reached")
        yield


def propagated_pending(peers, sink, verify, *, seconds=30, delay=0.2, clock=time.monotonic, sleep=time.sleep):
    if len(peers) != 4:
        raise RuntimeError("four native mempools required")
    deadline = clock() + seconds
    known = {}
    while True:
        rows = []
        for index, peer in enumerate(peers):
            if peer.call("getBlockDagInfo")["sink"] != sink:
                raise RuntimeError("pending source drifted")
            mem = peer.call("getMempoolEntries", dict(includeOrphanPool=True, filterTransactionPool=False))["mempoolEntries"]
            if type(mem) is not list or len(mem) > 1:
                raise RuntimeError("unexpected native mempool entries")
            if mem:
                row = verify(index + 1, mem[0])
                tx = row["transaction"]
                body = {k:tx[k] for k in ("version","inputs","outputs","lockTime","subnetworkId","gas","payload","mass")}
                identity = (row["transactionId"], body)
                if known and identity != next(iter(known.values())):
                    raise RuntimeError("observed native pending bodies differ")
                known[index] = identity
                rows.append(row)
            elif index in known:
                raise RuntimeError("previously observed native transaction disappeared")
        if any(p.call("getBlockDagInfo")["sink"] != sink for p in peers):
            raise RuntimeError("pending source drifted during observation")
        remaining = deadline - clock()
        if remaining <= 0:
            raise RuntimeError("four-peer native pending observation timed out")
        if len(rows) == 4:
            return rows
        sleep(min(delay, remaining))
