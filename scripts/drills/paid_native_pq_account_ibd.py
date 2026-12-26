"""Shallow native account IBD from one stopped hub. No signer, mining or clock advancement."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, ExitStack
import os
import re
import subprocess
import time

from paid_archive_file import read_public
from paid_devnet_checkpoint_four import archival_stores, copy_stopped_stores, digest, save, space
from paid_native_pq_account import dev_address, fence, keyed, one_coin, progress
from paid_native_pq_account_readback import audit, same
from palw_devnet_spent import pinned_carriage
from palw_fleet_pin import observe
from protected_claim_observation import require, unsigned


def require_disconnected(rows, genesis, sink, restart):
    require(len(rows) == len({r["peer"] for r in rows}) == 4 and all(r["peer"] and r["links"] == [] for r in rows)
            and genesis != sink and [r["sink"] for r in rows] == [sink]+[sink if restart else genesis]*3,
            "expected disconnected hub and three independent stores")


def check_storage(row, i, genesis, virtual, *, all_archival=False):
    require(type(row["version"]) is int and row["version"] == 1 and row["kind"] == "palwPrunedStorage"
            and row["isArchival"] is (all_archival or i % 2 == 0) and row["utxoIndex"] is True
            and row["pruningPoint"] == genesis and unsigned(row["pruningPointDaa"]) == 0
            and unsigned(row["nowDaa"]) == virtual and unsigned(row["pruningDepth"]) > virtual,
            "unexpected storage mode or pruning point")


def check_stores(current, source, previous):
    ids = [r["identitySha256"] for r in current]
    old = [r["identitySha256"] for r in source]
    require(len(set(ids)) == len(ids) == len(set(old)) == len(old) == 4
            and ids[0] == old[0] and set(ids[1:]).isdisjoint(old), "wrong source or reused follower database")
    if previous:
        same(current, previous, "store changed on restart")


def ibd_log(raw, endpoint, checkpoint):
    # Do not combine a body request from a failed session with a later success.
    peer = re.escape(endpoint.encode("ascii"))
    events = [line for line in raw.splitlines() if any(s in line for s in
              (b"IBD started with peer ", b"syncing ahead from current pruning point",
               b" missing block bodies to sync from peer ", b" block bodies (100%)", b"IBD with peer "))]
    require(len(events) == 5, "missing or ambiguous IBD attempt")
    start, ahead, request, processed, finish = events
    require(re.search(rb"IBD started with peer "+peer+rb"$", start)
            and ahead.endswith(b"syncing ahead from current pruning point")
            and re.search(rb"IBD with peer "+peer+rb" completed successfully$", finish), "wrong IBD session")
    missing = re.search(rb"IBD: ([1-9][0-9]*) missing block bodies to sync from peer "+peer+
                        rb" \(header sync complete; first [0-9a-f]{128} DAA [0-9]+, last ([0-9a-f]{128}) DAA ([0-9]+)\)$", request)
    done = re.search(rb"IBD: Processed ([1-9][0-9]*) block bodies \(100%\)$", processed)
    require(missing and done and int(missing[1]) == int(done[1]) == checkpoint["blue"]
            and missing[2].decode() == checkpoint["block"] and int(missing[3]) == checkpoint["daa"],
            "wrong IBD body count or selected endpoint")
    return int(done[1])


class AccountIbd:
    all_archival = False

    def __init__(self, source, home, stores, cli, node, *, hub=None):
        def read(path):
            return progress.decode(read_public(source, path, 1 << 20))

        self.home, self.stores, self.cli = home, stores, cli
        require(not home.is_relative_to(source), "use separate IBD output")
        record = audit(source)
        inspection = read("inspection.json")
        require(digest(node) == inspection["node"] and digest(cli) == inspection["cli"], "different source executables")
        self.original = inspection["manifest"]
        self.old = read("archival-stores.json")
        self.previous = None
        self.expected = read("account/reopened-balance.json")
        self.sink = self.expected["checkpoint"]["block"]
        self.address = self.expected["treasury"][0]["address"]
        self.state = read("account/rotate-accepted.json")["state"]
        self.owner = self.state["selectedPostState"]["owner"]
        self.receipts = [read(f"account/{op}-accepted.json")["receipt"] for op in ("register", "rotate")]
        prior = read("source-readback.json")
        self.begin = prior["checkpoint"]["block"]
        hub = source if hub is None else hub
        for name, target in [("paid-genesis-short-court.borsh", "paid-genesis-short-court.borsh"),
                             ("paid-native-pq.json", "paid-native-pq.json"), ("crossing/clock", "clock")]:
            with (home/target).open("xb") as stream:
                stream.write(read_public(hub, name, 1 << 20))
        self.clock = dict(KASPA_TEST_CLOCK_ISOLATED="1", MISAKA_PAID_DEVNET_CLOCK=str(home/"clock"),
                          MISAKA_PAID_DEVNET_CLOCK_FROM_MS=str(unsigned(prior["isolatedNativeCrossing"]["originMs"])))
        self.stamp = progress.decode(read_public(hub, "crossing/clock", 1024))
        payer = read_public(home, "paid-genesis-short-court.borsh", 99814)[13236:15828]
        self.payer = dev_address(payer)
        self.script = "000076c440"+keyed("kaspa-pq-v2/address/mldsa87", payer).hex()+"88a6"
        self.account = dev_address(read_public(source, "account/0.pub", 2656)[:2592])
        require(len({self.address, self.payer, self.account}) == 3, "unexpected account overlap")
        copy_stopped_stores(hub, home, stores[:1], self.original)
        require(all(not os.path.lexists(s/"db") for s in stores[1:]), "expected three fresh followers")
        self.baseline = record
        self.followers()

    def followers(self):
        save(self.home/"source.json", dict(baseline=self.baseline, identities=self.old, sink=self.sink, fresh=[2, 3, 4]))

    def check_start(self, rows, restart):
        require_disconnected(rows, self.original["genesis"], self.sink, restart)

    def before_links(self, phase, status, active, timeout):
        until = time.monotonic()+timeout
        while time.monotonic() < until:
            space(self.home)
            require(len(active) == 4 and all(p.poll() is None for p in active.values()), "node stopped before IBD")
            try:
                rows = [status(i, link=False) for i in range(4)]
            except (ConnectionError, TimeoutError):
                time.sleep(1)
                continue
            save(self.home/(phase+"-before.json"), rows)
            self.check_start(rows, phase == "restarted")
            self.peers = [r["peer"] for r in rows]
            return rows
        raise TimeoutError("disconnected checkpoint")

    def confirm(self, phase, block, rows, connect, manifest, profile, env, ports):
        require(block == self.sink and self.peers == [r["peer"] for r in rows], "IBD resolved to different peers or tip")
        self.hub_endpoint = f"127.0.0.1:{ports[0][0]}"
        if phase == "disconnected":
            require_disconnected(rows, manifest["genesis"], self.sink, True)
        genesis = manifest["genesis"]
        expected = self.expected
        virtual = expected["virtualDaa"]

        def wallet(i):
            args = [self.cli, "--network", "devnet-1", "--output", "json", "--rpc", f"127.0.0.1:{ports[i][2]}",
                    "--paid-devnet-profile", *profile[1:], "wallet", "native-pq", "status", "--owner", self.owner]
            return progress.decode(subprocess.check_output(args, cwd=self.home, env=env, timeout=180))

        with ExitStack() as stack:
            peers = [stack.enter_context(closing(connect(i))) for i in range(4)]

            def observe_all():
                return observe(peers, block, include_selected_daa=True, include_parent_daa=True)

            report = observe_all()
            same(report["checkpoint"], expected["checkpoint"], "post-IBD checkpoint differs")
            for i, (peer, node) in enumerate(zip(peers, report["nodes"], strict=True)):
                require(node["peer"] == self.peers[i] and node["sink"] == block
                        and unsigned(node["virtualDaa"]) == virtual and unsigned(node["importEpoch"]) == 0,
                        "wrong peer, tip or import epoch")
                reply = peer.call("getPalwFenceSchedule", dict(view="pruned-storage", key=""))
                require(reply["available"] is True and reply["found"] is True, "no storage view")
                storage = progress.decode(reply["viewJson"])
                check_storage(storage, i, genesis, virtual, all_archival=self.all_archival)
                active = fence(peer, virtual, expected["nativeActivation"])
                require(active["armed"] is True, "inactive native fence")
                image = pinned_carriage(peer, block)
                same(image, expected["carriage"], "wrong parent state")
                proofs = [progress.carrier.receipt(peer, self.begin, block, r["transactionId"], r["signedHash"])
                          for r in self.receipts]
                same(proofs, self.receipts, "wrong enrollment or rotation acceptance")

                def outputs(address):
                    return peer.call("getUtxosByAddresses", dict(addresses=[address]))["entries"]
                entries = sorted(outputs(self.address), key=lambda r: (r["outpoint"]["transactionId"], r["outpoint"]["index"]))
                same(entries, expected["treasury"], "changed treasury, bond or fee")
                change_rows = outputs(self.payer)
                change = one_coin(change_rows, expected["feeOutput"]["transactionId"], 0,
                                  expected["remaining"], self.script)
                require(change_rows[0]["address"] == self.payer and change["blockDaaScore"] == expected["feeDaa"],
                        "different change address or age")
                page = peer.call("getUtxosByAddressPage", dict(address=self.account, cursor="", limit=1000))
                require(page["entries"] == outputs(self.account) == [] and page["nextCursor"] == "",
                        "unexpected native owner funds")
                report.setdefault("observations", []).append(dict(storage=storage, fence=active, carriage=image,
                            receipts=proofs, treasury=entries, change=change_rows[0], ownerPage=page))
            with ThreadPoolExecutor(4) as pool:
                wallets = list(pool.map(wallet, range(4)))
            same(wallets, [self.state]*4, "different selected wallet policy")
            report["wallets"] = wallets
            final = observe_all()
            for key in ("checkpoint", "nodes"):
                same(final[key], report[key], "changed during observations")
            for i, peer in enumerate(peers):
                links = peer.call("getConnectedPeerInfo")["peerInfo"]
                same(sorted(p["id"] for p in links), sorted(rows[i]["links"]), "topology changed")
                require(all(p["is_ibd_peer"] is False for p in links), "IBD still active")
                require(not peer.call("getMempoolEntries", dict(includeOrphanPool=True,
                        filterTransactionPool=False))["mempoolEntries"], "nonempty mempool")
            same(progress.decode(read_public(self.home, "clock", 1024)), self.stamp, "clock moved")
            save(self.home/(phase+"-observations.json"), report)

    def shutdown(self, phase):
        current = archival_stores(self.stores)
        check_stores(current, self.old, self.previous)
        self.previous = current
        save(self.home/(phase+"-stores.json"), current)

    def report(self):
        counts = []
        for store in self.stores:
            logs = sorted(f for f in store.glob("*.log") if f.stem.isdecimal())
            require(len(logs) == 2, "missing session")
            if store != self.stores[0]:
                counts.append(ibd_log(read_public(store, logs[0].name, 64 << 20), self.hub_endpoint,
                                      self.expected["checkpoint"]))
        return dict(disconnectedStateVerified=True, scope="shallow native account IBD and cold restart only", sink=self.sink,
                    processedBodies=counts, generation=self.state["selectedPostState"]["account"]["generation"],
                    pruningPointImport=False, publicMeasurement=False)
