"""Compare the DAA 24338 isolated RC1 receiver to the frozen legacy and donor records.

Only the caller can attest to the running binary, DB directory and shutdown.
An imported DB has its own epoch. This is not a public fleet observation.
"""
from copy import deepcopy
from hashlib import sha256
import json

from palw_fleet_pin import selected
from protected_claim_observation import hash64
from testnet12_offline_db_migration import need, observe
from testnet12_reopen import boundary, kernel_rows

LEGACY = "1ca918787e68e06453c9085790e9ddaaed2f7b4abb0f730f0310cea47e7334ea"
MIGRATION = "f1ac374c8e2c0a8a2a110b4d241ce386b1aa44d946b44c04d12698b93051cad6"
DONOR = "01d5387c397936355a01272e0bf87a280f21490e4fa3af68895cd9584a32cfae"
RC1 = "d423c70c4d2844ccdb5a9c25bce7171e1a91daa2"
EXTRA = ("capacityAudit", "newAttemptOfClassNowScope", "miningAuthorization")
READS = ("getPalwAcceptanceReads", "getPalwRewardVesting", "getPalwSettlement", "getCoinSupply")
MIGRATED = ("parentCarriage", "obligations", "economicSnapshot")


def identical(a, b, label):
    # JSON numbers and booleans are distinct even where Python equality isn't.
    def encode(value):
        return json.dumps(value, sort_keys=True, allow_nan=False, separators=(",", ":"))
    need(encode(a) == encode(b), "different " + label)


def pinned(path, digest):
    data = path.read_bytes()
    need(sha256(data).hexdigest() == digest, "changed " + path.name)
    return json.loads(data)


def references(legacy, receipt, donor):
    old = pinned(legacy, LEGACY)
    migration = pinned(receipt, MIGRATION)
    src = pinned(donor, DONOR)
    trial = migration["trials"][2]
    cp = migration["checkpoint"]
    need(migration["outcome"] == "verified" and trial["binary"]["sourceCommit"] == RC1
         and trial["checkpoint"] == cp and cp["daa"] == 24338, "wrong migration")
    for name in MIGRATED:
        identical(src[name], trial[name], name)
    for key in ("header", "info", *READS):
        identical(src[key], old[key], key)
    identical(src["start"], src["end"], "donor boundary")
    identical(src["start"], dict(sink=old["dag"]["sink"], virtualDaa=old["dag"]["virtualDaaScore"],
              parents=sorted(old["dag"]["virtualParentHashes"]), importState=old["imp"]), "control boundary")
    need(src["start"]["sink"] == cp["block"] and src["header"]["hash"] == cp["block"]
         and src["info"]["hasUtxoIndex"] is True and len(src["claims"]) == 6, "wrong control")
    class LegacyRows:
        def call(self, method, params):
            need(method == "getPalwKernelRows" and params["hasCursor"] is False, "incomplete saved Kernel page")
            return old[method]
    identical(src["kernel"], kernel_rows(LegacyRows(), src["start"]["virtualDaa"]), "legacy Kernel")
    legacy_claims = deepcopy(src["claims"])
    for cid, row in legacy_claims.items():
        view = row["viewJson"]
        need(row["found"] is True and view["tipBlock"] == cp["block"] and view["claimId"] == cid
             and view["newAttemptOfClassNowScope"] == "g14-route-only"
             and view["miningAuthorization"]["scope"] == "common-model-policy", "wrong claim")
        for field in EXTRA:
            del view[field]  # Only project the RC1 donor for this legacy comparison.
    identical(legacy_claims, old["claims"], "legacy claims")
    return src, trial


def imported_receiver(cut, epoch):
    # The donor can be legacy-stable. This receiver already committed a
    # pruning import before the body phase, so its recorded epoch is positive.
    imp = cut["importState"]
    need(type(epoch) is int and 0 < epoch < 2**64 and type(imp["importSessionEpoch"]) is int
         and imp["importSessionEpoch"] == epoch and imp["importSessionAvailable"] is True
         and imp["pruningImportStable"] is True and imp["importSessionPhase"] == "idle"
         and imp["importSessionPoint"] == "", "receiver import")
    return imp


def capture(rpc, cfg, source, epoch):
    """Read a standalone receiver. Save the result before comparing to retain differences."""
    node, cp = cfg["candidateNode"], cfg["checkpoint"]
    start = boundary(rpc)
    imported_receiver(start, epoch)
    need(start["sink"] == source["start"]["sink"] == cp["block"], "wrong receiver")
    need(rpc.call("getConnectedPeerInfo")["peerInfo"] == [], "connected receiver")
    state = observe(rpc, cfg, node, selected)
    state["start"] = start
    state["info"] = rpc.call("getServerInfo")
    state["header"] = rpc.call("getBlock", dict(hash=cp["block"], includeTransactions=False))["block"]["header"]
    state["kernel"] = kernel_rows(rpc, start["virtualDaa"])
    state["claims"] = {}
    for cid in sorted(source["claims"]):
        reply = rpc.call("getPalwFenceSchedule", dict(view="claim-lifecycle", key=cid))
        if reply["viewJson"]:
            reply["viewJson"] = json.loads(reply["viewJson"])
        state["claims"][cid] = reply
    bonds = [row["outpoint"] for row in source["getPalwAcceptanceReads"]["outpoints"]]
    state["getPalwAcceptanceReads"] = rpc.call("getPalwAcceptanceReads", dict(reserveBlocks=[], outpoints=bonds))
    state["getPalwRewardVesting"] = rpc.call("getPalwRewardVesting", dict(claimId="", bond="", payoutAddress="",
                                                                       limit=100, after="", execAfter=""))
    state["getPalwSettlement"] = rpc.call("getPalwSettlement", dict(daaScore=cp["daa"]))
    state["getCoinSupply"] = rpc.call("getCoinSupply", {})
    need(rpc.call("getConnectedPeerInfo")["peerInfo"] == [], "reconnected receiver")
    state["end"] = boundary(rpc)
    return state


def compare(state, source, trial, epoch):
    identical(state["start"], state["end"], "receiver boundary")
    imp = imported_receiver(state["start"], epoch)
    need(type(state["importEpoch"]) is int and state["importEpoch"] == epoch, "receiver import")
    for k in ("sink", "virtualDaa", "parents"):
        identical(state["start"][k], source["start"][k], k)
    for k in ("checkpoint", "genesis", "params", "schedule", "peers"):
        identical(state[k], trial[k], k)
    # isSynced depends on peer availability. Record it separately on this offline DB.
    need(type(state["info"]["isSynced"]) is bool, "missing receiver sync status")
    for k in ("hasUtxoIndex", "networkId", "virtualDaaScore"):
        identical(state["info"][k], source["info"][k], k)
    for k in ("header", "kernel", "claims", *MIGRATED, *READS):
        identical(state[k], source[k], k)
    return dict(scope="isolated-receiver-only", importState=imp, kernelRows=state["kernel"]["totalRows"],
                reportedSynced=state["info"]["isSynced"],
                kernelRowsSha256=state["kernel"]["rowsSha256"], historicalClaims=len(state["claims"]),
                bonds=len(state["getPalwAcceptanceReads"]["outpoints"]), supply=state["getCoinSupply"],
                courtRows=state["obligations"]["courtRows"], settlement=state["economicSnapshot"]["settlement"],
                publicJoinVerified=False)


def resumed_interval(resume, received, pin, epoch, database):
    """Bind the completed body retry to the same DB and the immediate selected child.

    The caller verifies the transfer, build and stop file hashes. The second
    body request can cover another range. Only the first names this sink.
    """
    need(resume["scope"] == "resumed" and resume["ibdSuccess"] is True
         and resume["target"] == pin["block"], "no completed body retry")
    batches = resume["requests"]
    need(type(batches) is list and 1 <= len(batches) <= 2, "missing body range")
    for batch in batches:
        need(type(batch["missing"]) is int and type(batch["processed"]) is int
             and 0 < batch["missing"] == batch["processed"] < 2**64
             and type(batch["percent"]) is int and batch["percent"] == 100, "partial body range")
    need(batches[0]["last"] == pin["block"] and type(batches[0]["lastDaa"]) is int
         and batches[0]["lastDaa"] == pin["daa"], "different body endpoint")
    need(type(epoch) is int and 0 < epoch < 2**64 and type(received["epoch"]) is int
         and received["epoch"] == epoch, "different import generation")
    identical(received["actual"], pin, "transfer checkpoint")
    interval = received["accepted"]
    need(interval["removedChainBlockHashes"] == [] and interval["addedChainBlockHashes"] == [pin["block"]]
         and [row["acceptingBlockHash"] for row in interval["acceptedTransactionIds"]] == [pin["block"]],
         "wrong parent-to-child interval")
    ids = interval["acceptedTransactionIds"][0].get("acceptedTransactionIds")
    need(type(ids) is list and len({hash64(txid) for txid in ids}) == len(ids),
         "missing or duplicated accepted transaction IDs")
    need(type(database) is list and len(database) == 2 and all(type(n) is int and n > 0 for n in database),
         "missing DB identity")
    return deepcopy(dict(accepted=interval, db=database, epoch=epoch, pin=pin))


def compare_quarantined(state, source, trial, binding, observed):
    """Compare a standalone candidate against the donor and the actual resumed receiver."""
    for key in ("accepted", "pin", "db", "epoch"):
        identical(observed[key], binding[key], "reopen " + key)
    pin = binding["pin"]
    cp = dict(trial["checkpoint"])
    cp["parentState"] = cp.pop("parentStateRoot")
    identical(pin, dict(cp, **{k: trial[k] for k in ("genesis", "params", "schedule")}), "migration pin")
    result = compare(state, source, trial, binding["epoch"])
    need(result["reportedSynced"] is False, "previously quarantined receiver reported synced")
    return result
