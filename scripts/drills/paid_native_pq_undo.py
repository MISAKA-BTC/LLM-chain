"""Shallow account undo: authenticated paid prefix to a longer empty branch. No new transactions."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import json
from pathlib import Path
import subprocess

from paid_archive_file import read_public
from paid_devnet_archival_readback import readback, verify_phase
from paid_devnet_checkpoint_four import archival_stores, copy_stopped_stores, node_argv, save
from paid_native_pq_account import FLOAT, dev_address, fence, keyed, one_coin, progress, wallet_state
from paid_native_pq_account_ibd import AccountIbd, require_disconnected
from paid_native_pq_account_readback import audit, same
from paid_native_pq_account_reorg import check_fee, check_header, check_roots, check_switch, points, selected_path
from paid_native_pq_crossing import EMPTY_EXTENSION
from paid_native_pq_prefix import assert_empty_pool, read_owner, receiving_time, replay_prefix
from paid_native_pq_reorg_readback import read, validate_path
from palw_devnet_spent import pinned_carriage
from protected_claim_observation import hash64, require, unsigned


def clock(root, name):
    return progress.decode(read_public(root, name, 1024))


def reversal(paid, empty):
    same(paid[0], empty[0], "different branch origin")
    require(len(paid) == 6 and len(empty) == EMPTY_EXTENSION+1 and paid[-1]["daa"]-paid[0]["daa"] == 2
            and empty[-1]["daa"] > paid[-1]["daa"], "wrong shallow reversal boundary")
    for parent, child in zip(empty, empty[1:]):
        progress.verify_child(parent, child)
        require(child["blue"] == parent["blue"]+1, "nonlinear empty path")
    removed = [hash64(p["sink"]) for p in paid[:0:-1]]
    added = [hash64(p["sink"]) for p in empty[1:]]
    require(len(set([*removed, *added, empty[0]["sink"]])) == 1+len(removed)+len(added), "overlapping suffixes")
    return dict(common=empty[0]["sink"], removed=removed, added=added)


def no_payments(page, path, fork, receipts):
    check_switch(page, fork, [])
    check_roots(page, path, [])
    ids = [t for g in page["acceptedTransactionIds"] for t in g["acceptedTransactionIds"]]
    require(all(len(g["acceptedTransactionIds"]) == 1 for g in page["acceptedTransactionIds"])
            and all(r["transactionId"] not in ids for r in receipts), "unexpected carrier on empty branch")


def check_identities(stores, expected):
    same([r["identitySha256"] for r in stores], [r["identitySha256"] for r in expected], "different archived stores")


def prefix_evidence(prefix, source, base, chain, receipts, owner, balance, payer, script):
    same(read(prefix, "inspection"), read(source, "inspection"), "wrong archive binaries or profile")
    same(clock(prefix, "clock"), clock(source, "crossing/clock"), "wrong replay clock")
    events = read_public(source, "crossing/progress.jsonl", 16 << 20).splitlines()
    stamp = receiving_time(chain[:-1], map(progress.decode, events))
    receiver = dict(clock(source, "crossing/clock"), timestampMs=stamp)
    same(clock(prefix, "receiver-clock"), receiver, "wrong replay target clock")
    for name in ("paid-genesis-short-court.borsh", "paid-native-pq.json", "base-manifest.json"):
        require(read_public(prefix, name, 1 << 20) == read_public(source, name, 1 << 20), "wrong replay input")
    old = read(source, "archival-stores")
    same(read(prefix, "source"), dict(selected=old, base=base["stores"]), "wrong replay origin")
    peers = read(prefix, "synced-before")
    require_disconnected(peers, chain[0]["sink"], chain[-1]["sink"], False)
    ids = [r["peer"] for r in peers]
    tip = chain[-2]
    require({p.name for p in prefix.glob("replay-*.json")} ==
            {"replay-state.json", *(f"replay-{p['blue']}.json" for p in chain[1:-1])}, "incomplete replay")
    roots = []
    for point in chain[1:-1]:
        row = read(prefix, f"replay-{point['blue']}")
        header = row["header"]
        same(row, dict(source=ids[0], targets=ids[1:], point=point, header=header), "wrong replay target")
        require(header["hash"] == point["sink"] and unsigned(header["timestamp"]) == point["timestamp"]
                and unsigned(header["daaScore"]) == point["daa"] and unsigned(header["blueScore"]) == point["blue"]
                and header["palwStateRoot"] == point["parentRoot"] and header["parentsByLevel"][0] == [point["parent"]],
                "different replay header")
        hash64(header["utxoCommitment"])
        roots.append(hash64(header["acceptedIdMerkleRoot"]))
        for receipt in receipts:
            if receipt["acceptingBlock"] == point["sink"]:
                same(header["acceptedIdMerkleRoot"], receipt["acceptedRoot"], "wrong archived acceptance root")
    states = read(prefix, "replay-state")
    same([r["peer"] for r in states], ids[1:], "different replay peers")
    for row in states:
        same(row["owner"], owner, "different replay authority")
        same(row["receipts"], receipts, "missing signed receipt")
        coin = one_coin(row["fees"], balance["feeOutput"]["transactionId"], 0, balance["remaining"], script)
        require(row["fees"][0]["address"] == payer and unsigned(coin["blockDaaScore"]) == balance["feeDaa"],
                "wrong replay fee")
    stores = archival_stores([prefix/f"node-{n}" for n in range(1, 5)])
    same(stores, read(prefix, "archival-stores"), "replay DB changed")
    check_identities(stores, [old[0], *base["stores"][1:]])
    return stores, header, roots


class UndoPlan:
    def __init__(self, source, base, prefix, extended):
        self.prefix, self.extended = prefix, extended
        self.manifest = read(source, "inspection")["manifest"]
        original = readback(base)
        same(read(source, "source-readback"), original, "wrong paid ancestor")
        self.alternate = readback(extended, extended_from=base)
        same(read(extended, "inspection"), read(source, "inspection"), "different extension binaries or profile")
        self.balance = read(source, "account/reopened-balance")
        self.receipts = [read(source, "account/"+op+"-accepted")["receipt"] for op in ("register", "rotate")]
        chain = points(source)
        self.paid = replay_prefix(chain, self.receipts)
        self.empty = points(extended)
        same(points(base)[-1], self.empty[0], "incorrect common ancestor")
        self.fork = reversal(self.paid, self.empty)
        self.stamp = clock(extended, "crossing/clock")
        require(unsigned(self.stamp["timestampMs"]) >= unsigned(clock(source, "crossing/clock")["timestampMs"])
                and max(unsigned(p["timestamp"]) for p in chain+self.empty) <= self.stamp["timestampMs"]+132_000,
                "branch outside the extension clock")
        self.authority = read(source, "account/rotate-accepted")["state"]["selectedPostState"]
        self.paid_owner = dict(self.authority, selected=self.paid[-1]["sink"], daa=self.paid[-1]["daa"])
        self.vacant = dict(read(source, "account/register-before-wallets")[0]["selectedPostState"],
                           selected=self.empty[-1]["sink"], daa=self.empty[-1]["daa"])
        self.image = read(extended, "reopened-checkpoint")["carriage"]
        pub = read_public(source, "paid-genesis-short-court.borsh", 99814)[13236:15828]
        self.payer = dev_address(pub)
        self.script = "000076c440"+keyed("kaspa-pq-v2/address/mldsa87", pub).hex()+"88a6"
        self.outpoints = [self.manifest["premineTxid"]+":41"] + [r["transactionId"]+":0" for r in self.receipts]
        stores, self.header, self.roots = prefix_evidence(
            prefix, source, original, chain, self.receipts, self.paid_owner, self.balance, self.payer, self.script)
        self.empty_header = self.empty_path = None
        self.stores = [self.alternate["stores"][0], *stores[1:]]
        self.selected = self.empty[-1]["sink"]
        self.treasury = [r for r in self.balance["treasury"] if r["outpoint"]["transactionId"] == self.manifest["premineTxid"]]

    def verify(self, phase, rows, observations):
        before = phase == "before"
        disconnected = phase in ("before", "disconnected")
        if disconnected:
            require_disconnected(rows, self.paid[-1]["sink"], self.selected, not before)
        else:
            verify_phase(self.manifest, rows, None)
        require(len(observations) == len(rows) == 4, "missing account observer")
        for i, (node, obs) in enumerate(zip(rows, observations, strict=True)):
            old = before and i != 0
            chain = self.paid if old else self.empty
            point = chain[-1]
            sink = point["sink"]
            same(obs["point"], point, "wrong selected state")
            require(node["peer"] == obs["peer"] and node["sink"] == sink and obs["selected"] is True
                    and obs["epoch"] == 0 and obs["stable"] is True, "wrong observed tip")
            same(obs["links"], sorted(node["links"]), "unexpected connections")
            same(obs["pool"], [], "unexpected mempool")
            same(obs["fence"], dict(activationDaa=self.balance["nativeActivation"], virtualDaa=point["virtual"], armed=True),
                 "different fence")
            validate_path(obs["path"], chain)
            header = obs["header"]
            require(header["acceptedIdMerkleRoot"] == obs["path"][-1]["root"]
                    and unsigned(header["timestamp"]) == point["timestamp"], "wrong header commitment")
            if old:
                same(header, self.header, "different cold prefix")
                same([p["root"] for p in obs["path"][1:]], self.roots, "different archived prefix roots")
                image = obs["image"]
                require(image["root"] == point["parentRoot"] and image["parent"] == point["parent"]
                        and unsigned(image["bytes"]) > 0, "different paid parent")
                same(image, observations[1]["image"], "different paid parent image")
            else:
                check_header(header, self.alternate["checkpoint"])
                if not before:
                    same(header, self.empty_header, "changed empty source header")
                    same(obs["path"], self.empty_path, "changed empty source history")
                same(obs["image"], self.image, "different empty parent")
            same(obs["owner"], self.paid_owner if old else self.vacant, "wrong authority after branch selection")
            same(obs["proofs"], self.receipts if old else [None, None], "different selected carrier")
            same(obs["treasury"], self.balance["treasury"] if old else self.treasury, "different treasury or worker rewards")
            check_fee(obs["fee"], point, self.outpoints, old, self.script, self.balance)
            tx, index = self.outpoints[2 if old else 0].split(":")
            coin = one_coin(obs["index"], tx, int(index), self.balance["remaining"] if old else FLOAT, self.script)
            require(obs["index"][0]["address"] == self.payer
                    and unsigned(coin["blockDaaScore"]) == (self.balance["feeDaa"] if old else 0), "wrong fee age")
            if i and not before:
                require(obs["previousSelected"] is False, "paid tip remained selected")
                same(obs["previousHeader"], self.header, "different removed header")
                no_payments(obs["changes"], obs["path"], self.fork, self.receipts)
            if not old:
                same(obs["path"], observations[0]["path"], "inconsistent selected roots")
            elif i > 1:
                same(obs["path"], observations[1]["path"], "inconsistent paid roots")
        if before:
            same(observations[0]["path"][0], observations[1]["path"][0], "different branch point")
            self.empty_header, self.empty_path = observations[0]["header"], observations[0]["path"]


class AccountUndo(AccountIbd):
    def __init__(self, source, base, prefix, extended, *args):
        self.plan = UndoPlan(source, base, prefix, extended)
        super().__init__(source, *args, hub=extended)
        self.sink = self.plan.selected

    def followers(self):
        copy_stopped_stores(self.plan.prefix, self.home, self.stores[1:], self.original)
        save(self.home/"source.json", self.plan.stores)
        save(self.home/"fork.json", self.plan.fork)

    def check_start(self, rows, restart):
        require_disconnected(rows, self.plan.paid[-1]["sink"], self.sink, restart)

    def observe(self, connect, phase, rows):
        plan = self.plan
        records = []
        for i in range(4):
            old = phase == "before" and i != 0
            point = (plan.paid if old else plan.empty)[-1]
            ids, slot = ([self.peers[i]], 0) if phase in ("before", "disconnected") else (self.peers, i)
            sink = point["sink"]
            with closing(connect(i)) as peer:
                first = progress.sample(peer, self.original, ids, slot)
                epoch, _, selected, stable = first
                require(stable and selected == point and epoch == 0, "unstable selection or merged virtual parents")
                assert_empty_pool(peer)
                block = progress.block(peer, sink, True)
                proofs = [progress.carrier.receipt(peer, self.begin, sink, r["transactionId"], r["signedHash"])
                          for r in self.receipts]
                def outputs(address):
                    return peer.call("getUtxosByAddresses", dict(addresses=[address]))["entries"]
                treasury = sorted(outputs(self.address), key=lambda r: (r["outpoint"]["transactionId"], r["outpoint"]["index"]))
                links = peer.call("getConnectedPeerInfo")["peerInfo"]
                require(not any(p["is_ibd_peer"] for p in links), "IBD not finished")
                record = dict(peer=self.peers[i], point=selected, stable=stable, epoch=epoch,
                              selected=block["verboseData"]["isChainBlock"], header=block["header"],
                              links=sorted(p["id"] for p in links), proofs=proofs, treasury=treasury,
                              path=selected_path(peer, plan.fork, not old), owner=read_owner(peer, point, self.owner),
                              fence=fence(peer, point["virtual"], self.expected["nativeActivation"]),
                              fee=peer.call("getPalwAcceptanceReads", dict(reserveBlocks=[], outpoints=plan.outpoints)),
                              image=pinned_carriage(peer, sink), index=outputs(self.payer),
                              pool=peer.call("getMempoolEntries", dict(includeOrphanPool=True,
                                             filterTransactionPool=False))["mempoolEntries"])
                if i and phase != "before":
                    prior = plan.paid[-1]["sink"]
                    discarded = progress.block(peer, prior, True)
                    record.update(previousHeader=discarded["header"], previousSelected=discarded["verboseData"]["isChainBlock"],
                                  changes=peer.call("getVirtualChainFromBlock", dict(startHash=prior,
                                                    includeAcceptedTransactionIds=True, minConfirmationCount=None)))
                same(progress.sample(peer, self.original, ids, slot), first, "selection changed during observation")
                records.append(record)
        save(self.home/(phase+"-fork.json"), records)
        plan.verify(phase, rows, records)

    def confirm(self, phase, block, rows, connect, manifest, profile, env, ports):
        require(block == self.sink and [r["peer"] for r in rows] == self.peers, "unexpected undo tip or observers")
        self.observe(connect, phase, rows)
        def wallet(i):
            command = [self.cli, "--network", "devnet-1", "--output", "json", "--rpc", f"127.0.0.1:{ports[i][2]}",
                       "--paid-devnet-profile", *profile[1:], "wallet", "native-pq", "status", "--owner", self.owner]
            return progress.decode(subprocess.check_output(command, cwd=self.home, env=env, timeout=180))
        with ThreadPoolExecutor(4) as pool:
            replies = list(pool.map(wallet, range(4)))
        save(self.home/(phase+"-observations.json"), replies)
        check_wallet(self.plan, replies)
        for i in range(4):
            with closing(connect(i)) as peer:
                ids, slot = ([self.peers[i]], 0) if phase == "disconnected" else (self.peers, i)
                epoch, ready, point, stable = progress.sample(peer, manifest, ids, slot)
                require(stable and (ready or phase == "disconnected") and epoch == 0 and point == self.plan.empty[-1],
                        "reversal changed during wallet read")
                assert_empty_pool(peer)
        same(clock(self.home, "clock"), self.plan.stamp, "changed clock")

    def shutdown(self, phase):
        current = archival_stores(self.stores)
        check_identities(current, self.plan.stores)
        if self.previous:
            same(current, self.previous, "different stores at restart")
        self.previous = current
        save(self.home/(phase+"-stores.json"), current)

    def report(self):
        return summary(self.plan)


def check_wallet(plan, replies):
    row = wallet_state(replies, plan.manifest, plan.empty[-1], plan.authority["owner"], None)
    same(row["selectedPostState"], plan.vacant, "wallet still enrolled")
    require(row["committedRoot"] == plan.alternate["checkpoint"]["palwCommitment"]
            and row["parentDaa"] == plan.alternate["checkpoint"]["parentDaa"], "different wallet root")


def summary(plan):
    return dict(scope="native enrollment and rotation reversal", switched=3, removed=len(plan.fork["removed"]),
                added=len(plan.fork["added"]), originalFeeCoin=FLOAT, sink=plan.selected,
                paidJobUndo=False, publicMeasurement=False)


def launch_paths(source):
    # Resolve only the sealed trial's public argv. Do not follow paths inside untrusted records.
    paths = set()
    for i in range(1, 5):
        store = source/f"node-{i}"
        launches = [read(store, p.stem) for p in store.glob("*.json") if p.stem.isdecimal()]
        require(len(launches) == 2, "wrong number of source launches")
        paths.update((row[0], row[5]) for row in launches)
    require(len(paths) == 1, "different original executable or economics")
    return paths.pop()


def sessions(home, manifest, port, times, *, restarted, launch):
    node, economics = launch
    check_count = 2 if restarted else 1
    for i, stamp in enumerate(times):
        store = home/f"node-{i+1}"
        logs = sorted(p for p in store.glob("*.log") if p.stem.isdecimal())
        require(len(logs) == check_count, "wrong number of node sessions")
        for log in logs:
            argv = read(store, log.stem)
            profile = ["devnet-1", str(home/"paid-genesis-short-court.borsh"), manifest["manifestSha256"], economics,
                       "--paid-native-pq", str(home/"paid-native-pq.json"), manifest["nativePqTrial"]["inputSha256"]]
            same(argv, node_argv(node, profile, store, [port+10*i+j for j in range(5)], i, True), "wrong launch")
            lines = read_public(store, log.name, 64 << 20).splitlines()
            starts = [int(m[1]) for line in lines if (m := progress.START.fullmatch(line))]
            require(starts == [stamp] and all(b"[private-historical-clock]" not in line for line in lines),
                    "unexpected replay or undo clock")


def verify_undo(home, source, base, prefix, extended, port, prefix_port):
    audit(source)
    plan = UndoPlan(source, base, prefix, extended)
    same(read(home, "inspection"), read(source, "inspection"), "different undo profile")
    for name in ("paid-genesis-short-court.borsh", "paid-native-pq.json", "base-manifest.json"):
        require(read_public(home, name, 1 << 20) == read_public(source, name, 1 << 20), "wrong undo input")
    same(read(home, "source"), plan.stores, "different starting stores")
    same(read(home, "fork"), plan.fork, "wrong branch pair")
    same(clock(home, "clock"), plan.stamp, "different fixed clock")
    launch = launch_paths(source)
    sessions(home, plan.manifest, port, [plan.stamp["timestampMs"]]*4, restarted=True, launch=launch)
    original = clock(prefix, "clock")
    targets = clock(prefix, "receiver-clock")
    sessions(prefix, plan.manifest, prefix_port, [original["timestampMs"]]+[targets["timestampMs"]]*3, restarted=False, launch=launch)
    actual = archival_stores([home/f"node-{i+1}" for i in range(4)])
    check_identities(actual, plan.stores)
    prior = None
    for phase in ("before", "synced", "disconnected", "restarted"):
        before = read(home, ("synced" if phase in ("before", "synced") else "restarted")+"-before")
        if phase in ("synced", "restarted"):
            rows = read(home, phase)
            same([r["peer"] for r in rows], [r["peer"] for r in before], "different peers after connecting")
            same(read(home, phase+"-stores"), actual, "different DB at shutdown")
        else:
            rows = before
        observations = read(home, phase+"-fork")
        plan.verify(phase, rows, observations)
        if phase != "before":
            replies = read(home, phase+"-observations")
            check_wallet(plan, replies)
            records = [{k: v for k, v in row.items() if k not in ("peer", "links")} for row in observations]
            if prior is not None:
                same((records, replies), prior, "changed at restart")
            prior = records, replies
    return summary(plan)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    for name in ("source", "base", "prefix", "extended"):
        parser.add_argument("--"+name, type=Path, required=True)
    parser.add_argument("--port-base", type=int, required=True)
    parser.add_argument("--prefix-port", type=int, required=True)
    args = parser.parse_args()
    paths = [p.resolve(strict=True) for p in (args.directory, args.source, args.base, args.prefix, args.extended)]
    print(json.dumps(verify_undo(*paths, args.port_base, args.prefix_port), indent=2))
