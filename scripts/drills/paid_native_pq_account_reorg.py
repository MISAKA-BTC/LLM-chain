"""Observe an ordinary selected-chain switch from a short, empty fork onto an enrolled account."""
from contextlib import closing

from paid_archive_file import read_public
from paid_devnet_archival_readback import readback
from paid_devnet_checkpoint_four import archival_stores, copy_stopped_stores, initial_money, save
from paid_native_pq_account import FLOAT, fence, one_coin, progress
from paid_native_pq_account_ibd import AccountIbd
from paid_native_pq_account_readback import same
from palw_devnet_spent import pinned_carriage
from protected_claim_observation import hash64, require, unsigned


def points(home):
    raw = read_public(home, "crossing/progress.jsonl", 16 << 20)
    return [r["point"] for line in raw.splitlines() if "point" in (r := progress.decode(line))]


def divergence(empty, first, paid):
    same(empty[0], first[0], "different common parent")
    same(first[-1], paid[0], "wrong funded parent")
    require(len(empty) == len(first) == 5 and len(paid) == 7
            and empty[0]["blue"] == 127 and empty[-1]["daa"] < paid[-1]["daa"],
            "expected short shallow fork and a longer paid chain")
    for branch in (empty, first, paid):
        for i, (parent, child) in enumerate(zip(branch, branch[1:])):
            progress.verify_child(parent, child, transactions=2 if branch is paid and i in (0, 3) else 1)
            require(child["blue"] == parent["blue"]+1, "unexpected branch width")
    removed = [hash64(r["sink"]) for r in empty[:0:-1]]
    added = [hash64(r["sink"]) for r in first[1:]+paid[1:]]
    require(len(set([empty[0]["sink"], *removed, *added])) == 15, "suffixes intersect")
    return dict(common=empty[0]["sink"], removed=removed, added=added)


def checked_fork(empty, first, paid, short, canonical, stamp):
    fork = divergence(empty, first, paid)
    anchor = short["checkpoint"]
    require(stamp["genesis"] == anchor["genesis"]
            and max(unsigned(p["timestamp"]) for p in empty+first+paid) <= unsigned(stamp["timestampMs"])+132_000,
            "branch outside the paid clock lead cap")
    require(0 <= empty[-1]["daa"] - empty[0]["daa"] <= 2 and anchor["block"] == empty[-1]["sink"]
            and unsigned(short["isolatedNativeCrossing"]["originMs"])
            == unsigned(canonical["isolatedNativeCrossing"]["originMs"]), "different origin or non-shallow cut")
    for key in ("genesis", "params", "schedule", "utxoCommitment"):
        same(anchor[key], canonical["checkpoint"][key], "foreign empty branch")
    same(short["money"], canonical["money"], "empty branch changed original treasury")
    return fork


def check_header(header, checkpoint):
    expected = dict(hash=checkpoint["block"], blueScore=checkpoint["blue"], daaScore=checkpoint["daa"],
                    palwStateRoot=hash64(checkpoint["palwCommitment"]), utxoCommitment=hash64(checkpoint["utxoCommitment"]))
    same({k: header.get(k) for k in expected}, expected, "header differs from original checkpoint")
    parents = header.get("parentsByLevel")
    require(type(parents) is list and parents and parents[0] == [checkpoint["parent"]], "wrong level-zero parent")


def check_switch(page, fork, receipts):
    same(page["removedChainBlockHashes"], fork["removed"], "different removed suffix")
    same(page["addedChainBlockHashes"], fork["added"], "different selected suffix")
    groups = page["acceptedTransactionIds"]
    same([g["acceptingBlockHash"] for g in groups], fork["added"], "wrong acceptance order")
    hashes = []
    for group in groups:
        block = group["acceptingBlockHash"]
        ids = group["acceptedTransactionIds"]
        require(type(ids) is list, "missing accepted IDs")
        hashes.extend((hash64(t), block) for t in ids)
    for receipt in receipts:
        same([block for txid, block in hashes if txid == receipt["transactionId"]],
             [receipt["acceptingBlock"]], "missing, duplicate or moved account payment")


def selected_path(peer, fork, paid):
    suffix = fork["added"] if paid else fork["removed"][::-1]
    path = []
    for block in [fork["common"], *suffix]:
        result = progress.block(peer, block)
        h, verbose = result["header"], result["verboseData"]
        require(h["hash"] == verbose["hash"] == block and verbose["isChainBlock"] is True
                and (not path or verbose["selectedParentHash"] == path[-1]["block"]), "broken selected path")
        path.append(dict(block=block, parent=verbose["selectedParentHash"], daa=unsigned(h["daaScore"]),
                         blue=unsigned(h["blueScore"]), root=h["acceptedIdMerkleRoot"]))
    return path


def check_roots(page, path, receipts):
    root = path[0]["root"]
    for group, child in zip(page["acceptedTransactionIds"], path[1:], strict=True):
        root = progress.carrier.chained(root, group["acceptedTransactionIds"])
        require(child["block"] == group["acceptingBlockHash"] and root == child["root"],
                "acceptance root or order differs from header")
        for receipt in receipts:
            if receipt["acceptingBlock"] == child["block"]:
                require(receipt["acceptedRoot"] == root and child["daa"] == receipt["acceptingDaa"],
                        "different payment commitment")


def check_fee(page, point, outpoints, paid, script, balance):
    rows = page["outpoints"]
    require(page["available"] is True and page["sink"] == point["sink"]
            and unsigned(page["virtualDaa"]) == point["virtual"] and page["reserveBalances"] == [],
            "wrong virtual UTXO selection")
    same([r["outpoint"] for r in rows], outpoints, "wrong fee outpoint order")
    same([r["present"] for r in rows], [not paid, False, paid], "wrong fee transition")
    coin = rows[2 if paid else 0]
    require(coin["isCoinbase"] is False and unsigned(coin["amount"]) == (balance["remaining"] if paid else FLOAT)
            and unsigned(coin["blockDaaScore"]) == (balance["feeDaa"] if paid else 0)
            and unsigned(coin["scriptVersion"]) == 0 and "0000"+coin["scriptHex"] == script, "wrong virtual fee coin")


class AccountReorg(AccountIbd):
    all_archival = True

    def __init__(self, source, common, short, *args):
        self.short = readback(short)
        canonical = readback(common)
        self.short_store = short
        self.short_image = progress.decode(read_public(short, "reopened-checkpoint.json", 1 << 20))["carriage"]
        self.empty, first, paid = points(short), points(common), points(source)
        stamp = progress.decode(read_public(source, "crossing/clock", 1024))
        self.paid = paid[-1]
        self.fork = checked_fork(self.empty, first, paid, self.short, canonical, stamp)
        same(progress.decode(read_public(source, "source-readback.json", 1 << 20)), canonical, "foreign paid anchor")
        super().__init__(source, *args)
        self.vacant = progress.decode(read_public(source, "account/register-before-wallets.json", 1 << 20))[0]["selectedPostState"]
        self.outpoints = [self.original["premineTxid"]+":41"] + [r["transactionId"]+":0" for r in self.receipts]

    def followers(self):
        copy_stopped_stores(self.short_store, self.home, self.stores[1:], self.original)
        save(self.home/"fork.json", self.fork)
        save(self.home/"source.json", dict(selected=self.old, alternate=self.short["stores"]))

    def check_start(self, rows, restart):
        start = self.sink if restart else self.empty[-1]["sink"]
        require(len(rows) == len({r["peer"] for r in rows}) == 4 and all(not r["links"] for r in rows)
                and [r["sink"] for r in rows] == [self.sink, start, start, start], "wrong disconnected forks")

    def observe_fork(self, connect, phase):
        before = phase == "before"
        observations = []
        for i in range(4):
            paid = not before or i == 0
            point = self.paid if paid else self.empty[-1]
            sink = point["sink"]
            with closing(connect(i)) as peer:
                def pin():
                    dag = peer.call("getBlockDagInfo")
                    status = peer.call("getPalwNodeStatus")
                    require(dag["sink"] == sink and dag["virtualParentHashes"] == [sink]
                            and unsigned(dag["virtualDaaScore"]) == point["virtual"]
                            and unsigned(status["importSessionEpoch"]) == 0 and status["pruningImportStable"] is True
                            and status["importSessionAvailable"] is True and status["importSessionPhase"] in ("legacy-stable", "idle")
                            and peer.call("getInfo")["p2pId"] == self.peers[i], "unstable fork observation")
                    if phase in ("before", "disconnected"):
                        require(peer.call("getConnectedPeerInfo")["peerInfo"] == [], "unexpected fork connection")

                    return dag["virtualParentHashes"]

                parents = pin()
                block = progress.block(peer, sink, True)
                header = block["header"]
                check_header(header, (self.expected if paid else self.short)["checkpoint"])
                require(block["verboseData"]["isChainBlock"] is True, "wrong selected block")
                require(fence(peer, point["virtual"], self.expected["nativeActivation"])["armed"] is True, "inactive fence")
                current = peer.call("getPalwFenceSchedule", dict(view="paid-native-pq-account-v1", key=sink+":"+self.owner))
                require(current["available"] is True and current["found"] is True and current["nowDaa"] == point["daa"],
                        "account not pinned")
                owner = progress.decode(current["viewJson"])
                same(owner, self.state["selectedPostState"] if paid else dict(self.vacant, selected=sink, daa=point["daa"]),
                     "incorrect fork owner")
                page = peer.call("getPalwAcceptanceReads", dict(reserveBlocks=[], outpoints=self.outpoints))
                check_fee(page, point, self.outpoints, paid, self.script, self.expected)
                coins = peer.call("getUtxosByAddresses", dict(addresses=[self.payer]))["entries"]
                txid, ix = self.outpoints[2 if paid else 0].split(":")
                coin = one_coin(coins, txid, int(ix), self.expected["remaining"] if paid else FLOAT, self.script)
                require(coin["blockDaaScore"] == (self.expected["feeDaa"] if paid else 0), "wrong fee age")
                treasury = None
                if not paid:
                    treasury = initial_money(peer, self.address, self.original["premineTxid"])
                    same(treasury, self.short["money"], "changed bonds")
                image = pinned_carriage(peer, sink)
                same(image, self.expected["carriage"] if paid else self.short_image, "different parent state")
                path = selected_path(peer, self.fork, paid)
                result = dict(peer=self.peers[i], path=path, header=header, owner=owner, fee=page, index=coins, carriage=image,
                              selected=block["verboseData"]["isChainBlock"], virtualParents=parents, emptyTreasury=treasury)
                if i and not before:
                    old = self.empty[-1]["sink"]
                    discarded = progress.block(peer, old, True)
                    check_header(discarded["header"], self.short["checkpoint"])
                    require(discarded["verboseData"]["isChainBlock"] is False,
                            "previous tip is still selected")
                    changes = peer.call("getVirtualChainFromBlock", dict(startHash=old, includeAcceptedTransactionIds=True,
                                                                         minConfirmationCount=None))
                    check_switch(changes, self.fork, self.receipts)
                    check_roots(changes, path, self.receipts)
                    result.update(oldSelected=discarded["verboseData"]["isChainBlock"],
                                  previousHeader=discarded["header"], changes=changes)
                pin()
                observations.append(result)
        canonical = observations[0]["path"]
        for other in observations[1:]:
            if before:
                same(other["path"][0], canonical[0], "fork point differs")
                same(other["path"], observations[1]["path"], "empty paths disagree")
            else:
                same(other["path"], canonical, "selected paths disagree")
        save(self.home/(phase+"-fork.json"), observations)

    def shutdown(self, phase):
        current = archival_stores(self.stores)
        expected = [self.old[0], *self.short["stores"][1:]]
        same([r["identitySha256"] for r in current], [r["identitySha256"] for r in expected],
             "wrong fork DB identities")
        if self.previous:
            same(current, self.previous, "changed stores during restart")
        self.previous = current
        save(self.home/(phase+"-stores.json"), current)

    def report(self):
        return dict(scope="short heartbeat branch replaced by enrolled branch", sink=self.sink,
                    switched=3, removed=len(self.fork["removed"]), added=len(self.fork["added"]),
                    generation=self.state["selectedPostState"]["account"]["generation"],
                    paidUndo=False, publicMeasurement=False)
