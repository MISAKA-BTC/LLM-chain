"""Replay five selected blocks from a disconnected archive onto three cold loopback copies."""
from contextlib import closing, ExitStack
import time

from paid_archive_file import read_public
from paid_devnet_archival_readback import readback
from paid_devnet_checkpoint_four import archival_stores, copy_stopped_stores, save, space
from paid_native_pq_account import one_coin, progress
from paid_native_pq_account_ibd import AccountIbd, require_disconnected
from paid_native_pq_account_readback import same
from paid_native_pq_account_reorg import points
from protected_claim_observation import require, unsigned


def replay_prefix(chain, receipts):
    require(len(chain) == 7 and len(receipts) == 2 and chain[0]["blue"] == 131, "wrong account history")
    for i, (parent, child) in enumerate(zip(chain, chain[1:])):
        progress.verify_child(parent, child, transactions=2 if i in (0, 3) else 1)
        require(child["blue"] == parent["blue"]+1, "unexpected account width")
    for receipt, index in zip(receipts, (2, 5)):
        require(receipt["acceptingBlock"] == chain[index]["sink"] and receipt["acceptingDaa"] == chain[index]["daa"]
                and receipt["sources"] == [chain[index-1]["sink"]], "different account acceptance")
    require(chain[-2]["daa"]-chain[0]["daa"] == 2 < chain[-1]["daa"]-chain[0]["daa"],
            "expected the last shallow point before a deeper confirmation")
    return chain[:-1]


def receiving_time(prefix, events):
    newest = max(unsigned(p["timestamp"]) for p in prefix)
    candidates = [unsigned(r["requestedMs"]) for r in events if r.get("clockAcknowledged") == 4
                  and r.get("permittedParent") == prefix[-2]["sink"] and unsigned(r["requestedMs"]) >= newest]
    # Isolated two-minute blocks and 264 samples. The node still decides isSynced.
    require(candidates and min(candidates) < unsigned(prefix[0]["timestamp"]) + 264*120_000//4,
            "no common historical clock within the freshness window")
    return min(candidates)


def verify_body(body, point, receipts):
    h, meta, txs = body["header"], body["verboseData"], body["transactions"]
    block = point["sink"]
    require(h["hash"] == meta["hash"] == block and meta["isChainBlock"] is True
            and h["parentsByLevel"][0] == [point["parent"]] and meta["selectedParentHash"] == point["parent"]
            and unsigned(h["timestamp"]) == point["timestamp"] and unsigned(h["blueScore"]) == point["blue"]
            and unsigned(h["daaScore"]) == point["daa"] and h["palwStateRoot"] == point["parentRoot"]
            and len(txs) == point["transactions"] and txs[0]["subnetworkId"] == "01"+"00"*19 and not txs[0]["inputs"],
            "different archived block")
    ids = meta["transactionIds"]
    same(ids, [tx["verboseData"]["transactionId"] for tx in txs], "different transaction order")
    expected = [r for r in receipts if r["sources"] == [block]]
    same(ids[1:], [r["transactionId"] for r in expected], "different archived carrier")
    require(progress.carrier.verify_body(body, block, ids[0], txs[0]["verboseData"]["hash"]), "bad coinbase")
    for receipt in expected:
        require(progress.carrier.verify_body(body, block, receipt["transactionId"], receipt["signedHash"]),
                "wrong signed transaction")


def assert_empty_pool(peer):
    same(peer.call("getMempoolEntries", dict(includeOrphanPool=True, filterTransactionPool=False))["mempoolEntries"],
         [], "unexpected transaction or orphan")


def read_owner(peer, point, owner):
    block = point["sink"]
    reply = peer.call("getPalwFenceSchedule", dict(view="paid-native-pq-account-v1", key=block+":"+owner))
    require(reply["available"] is True and reply["found"] is True and unsigned(reply["nowDaa"]) == point["daa"],
            "account not pinned")
    return progress.decode(reply["viewJson"])


class AccountPrefix(AccountIbd):
    def __init__(self, source, base, *args):
        self.base = base
        self.saved = readback(base)
        same(self.saved, progress.decode(read_public(source, "source-readback.json", 1 << 20)), "foreign archive base")
        super().__init__(source, *args)
        self.chain = points(source)
        self.prefix = replay_prefix(self.chain, self.receipts)
        same(self.prefix[0], points(base)[-1], "different archive ancestor")
        events = read_public(source, "crossing/progress.jsonl", 16 << 20).splitlines()
        stamp = receiving_time(self.prefix, map(progress.decode, events))
        require(stamp <= self.stamp["timestampMs"], "receiver clock later than archive")
        self.receiver_clock = self.home/"receiver-clock"
        progress.issue_once(self.receiver_clock, dict(self.stamp, timestampMs=stamp))

    def followers(self):
        copy_stopped_stores(self.base, self.home, self.stores[1:], self.original)
        save(self.home/"source.json", dict(selected=self.old, base=self.saved["stores"]))

    def check_start(self, rows, restart):
        require(not restart, "cannot resume a partial history replay")
        require_disconnected(rows, self.begin, self.sink, False)

    def replay(self, connect, status, active, ports, timeout):
        self.before_links("synced", status, active, timeout)
        until = time.monotonic()+timeout
        with ExitStack() as stack:
            source, *targets = [stack.enter_context(closing(connect(i))) for i in range(4)]
            def pin_source():
                sample = progress.sample(source, self.original, self.peers[:1], 0)
                require(sample[0] == 0 and sample[3] and sample[2] == self.chain[-1], "archive changed or connected")
                assert_empty_pool(source)
            pin_source()
            bodies = []
            for point in self.prefix[1:]:
                body = progress.block(source, point["sink"], True)
                verify_body(body, point, self.receipts)
                bodies.append(body)
            pin_source()
            for target in targets[1:]:
                target.call("addPeer", dict(peerAddress=dict(ip="127.0.0.1", port=ports[1][0]), isPermanent=True))

            def wait_for(point, previous=None):
                deadline = min(until, time.monotonic()+90)
                while time.monotonic() < deadline:
                    space(self.home)
                    require(len(active) == 4 and all(p.poll() is None for p in active.values()), "node stopped during replay")
                    samples = [progress.sample(p, self.original, self.peers[1:], i) for i, p in enumerate(targets)]
                    require(all(epoch == 0 and row in (point, previous) for epoch, _, row, _ in samples),
                            "unexpected replay selection")
                    if all(ready and stable and row == point for _, ready, row, stable in samples):
                        return
                    time.sleep(.3)
                raise TimeoutError("cold prefix peers did not converge")

            wait_for(self.prefix[0])
            for parent, point, body in zip(self.prefix[:-1], self.prefix[1:], bodies, strict=True):
                pin_source()
                for peer in targets:
                    assert_empty_pool(peer)
                record = dict(point=point, source=self.peers[0], targets=self.peers[1:], header=body["header"])
                progress.issue_once(self.home/f"replay-{point['blue']}.json", record)
                reply = targets[0].call("submitBlock", dict(block=body, allowNonDAABlocks=False))
                require(reply["report"]["type"] == "success", "archive body not accepted")
                wait_for(point, parent)
                for peer in targets:
                    copy = progress.block(peer, point["sink"], True)
                    verify_body(copy, point, self.receipts)
                    same(copy["header"], body["header"], "replayed header differs")
            pin_source()
            rows = []
            point = self.prefix[-1]
            for peer in targets:
                assert_empty_pool(peer)
                proofs = [progress.carrier.receipt(peer, self.begin, point["sink"], r["transactionId"], r["signedHash"])
                          for r in self.receipts]
                same(proofs, self.receipts, "wrong fee-backed receipt")
                owner = read_owner(peer, point, self.owner)
                fees = peer.call("getUtxosByAddresses", dict(addresses=[self.payer]))["entries"]
                rows.append(dict(receipts=proofs, owner=owner, fees=fees, peer=peer.call("getInfo")["p2pId"]))
            save(self.home/"replay-state.json", rows)
            same([r["peer"] for r in rows], self.peers[1:], "prefix peers changed")
            for row in rows:
                same(row["owner"], dict(self.state["selectedPostState"], selected=point["sink"], daa=point["daa"]),
                     "different post-rotation owner at acceptance")
                coin = one_coin(row["fees"], self.expected["feeOutput"]["transactionId"], 0,
                                self.expected["remaining"], self.script)
                require(row["fees"][0]["address"] == self.payer and coin["blockDaaScore"] == self.expected["feeDaa"],
                        "different fee owner or age at acceptance")
            wait_for(point)

    def finish(self):
        stores = archival_stores(self.stores)
        expected = [self.old[0], *self.saved["stores"][1:]]
        same([r["identitySha256"] for r in stores], [r["identitySha256"] for r in expected], "wrong historical stores")
        save(self.home/"archival-stores.json", stores)
        return dict(scope="historical prefix replay", blocks=5, copies=3, tip=self.prefix[-1], publicMeasurement=False)
