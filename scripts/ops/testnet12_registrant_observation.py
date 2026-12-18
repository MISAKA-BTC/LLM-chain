"""Read-only ordinary T12 model and 135M registrant diagnostic.

No fee input selection, amounts, address, transaction creation, or private material.
The current RPC projection is not the selected parent's authenticated carriage.
"""
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
from datetime import datetime, timezone
from hashlib import blake2b, sha256
import json
from pathlib import Path
import sys
import time

from testnet12_public_fence_observe import admission_read, registrant_address, WsRpc
from testnet12_public_fence_preflight import IDENTITY, digest64, require, uint
from testnet12_mad2_fee_probe import MATURITY_DAA
from smol_admission_carriers import CONSENT_FEE_INPUT, point
from palw_fleet_pin import identity, selected
from paid_model_admission_fleet import expected_ids, read_admission, read_classes, registration, selected_economics, BASE

REFERENCE = Path(__file__).resolve().parents[2]/"docs/evidence/palw/devnet-seven-1216/registry.json"


def digest(x):
    return sha256(json.dumps(x, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()).hexdigest()


def index(peer, address, script):
    coins, cursors, cursor = {}, set(), ""
    while True:
        page = peer.call("getUtxosByAddressPage", dict(address=address, cursor=cursor, limit=1000))
        entries = page["entries"]
        require(isinstance(entries, list) and len(entries) <= 1000, "bad address page")
        for item in entries:
            k, coin = point(item["outpoint"]), item["utxoEntry"]
            require(k not in coins and coin["scriptPublicKey"] == script and type(coin["isCoinbase"]) is bool
                    and uint(coin["blockDaaScore"]) and uint(coin["amount"]), "bad indexed output")
            coins[k] = coin
        cursor = page["nextCursor"]
        require(isinstance(cursor, str), "bad cursor")
        if not cursor:
            break
        require(entries and cursor not in cursors and len(cursors) < 100, "repeated or oversized pagination")
        cursors.add(cursor)
    full = peer.call("getUtxosByAddresses", dict(addresses=[address]))["entries"]
    require(isinstance(full, list) and len(full) == len(coins) and digest({point(e["outpoint"]): e["utxoEntry"] for e in full}) == digest(coins),
            "address views disagree")
    pool = peer.call("getMempoolEntriesByAddresses", dict(
        addresses=[address], includeOrphanPool=True, filterTransactionPool=False))["entries"]
    require(isinstance(pool, list), "missing mempool list")
    used = {point(i["previousOutpoint"]) for group in pool for e in group["sending"] + group["receiving"]
            for i in e["transaction"]["inputs"]}
    return coins, used


def inspect_outputs(peer, address, script, locks, cp, *, pricing=None):
    coins, used = index(peer, address, script)
    observed = sorted(k for k, v in coins.items() if k not in locks and k not in used and k != CONSENT_FEE_INPUT
                      and 0 < v["amount"] and v["blockDaaScore"] < cp["daa"]
                      and (not v["isCoinbase"] or v["blockDaaScore"] + MATURITY_DAA <= cp["daa"]))
    require(len(observed) <= 32, "too many outputs for bounded stake check")
    stake = [peer.call("getStakeBond", dict(bondOutpoint=k))["available"] for k in observed]
    require(all(type(v) is bool for v in stake), "unknown stake status")
    if observed:
        result = peer.call("getPalwAcceptanceReads", dict(reserveBlocks=[], outpoints=observed))
        require(result["available"] is True and result["sink"] == cp["block"]
                and result["virtualDaa"] == cp["virtualDaa"] and result["reserveBalances"] == []
                and [r["outpoint"] for r in result["outpoints"]] == observed, "moved acceptance view")
        for r in result["outpoints"]:
            v = coins[r["outpoint"]]
            require(r["present"] is True and uint(r["amount"]) and r["amount"] == v["amount"]
                    and uint(r["blockDaaScore"]) and r["blockDaaScore"] == v["blockDaaScore"]
                    and r["isCoinbase"] is v["isCoinbase"] and uint(r["scriptVersion"]) and r["scriptVersion"] < 65536
                    and format(r["scriptVersion"], "04x") + r["scriptHex"] == script, "different ledger output")
    again, pending = index(peer, address, script)
    require(digest(coins) == digest(again) and used == pending, "address or mempool changed")
    pricing_result = {}
    if pricing is not None:
        amounts = [coins[k]["amount"] for k, held in zip(observed, stake, strict=True) if not held]
        pricing_result["unsignedPricing"] = pricing(peer, cp, amounts, locks)
    return dict(**pricing_result, indexed=len(coins), indexSha256=digest(coins), held=len(locks.intersection(coins)),
                pending=len(used.intersection(coins)), checked=len(observed), stake=sum(stake),
                unexcluded=len(observed)-sum(stake), checksSha256=digest(list(zip(observed, stake))))


def registrant(peer, cp, ref, *, pricing=None):
    def facts():
        status = admission_read(peer, ref["classId"], binding=True)
        model = status["model"]
        require(status["kind"] == "palwMad2Admission" and ref["containerBinding"] is not None
                and status["selectedBlock"] == cp["block"] and status["selectedDaa"] == cp["daa"]
                and status["nowDaa"] == cp["nowDaa"] and model["containerBinding"] == ref["containerBinding"]
                and model["registeredTirInventoryRoot"] == ref["artifactRoot"], "wrong binding or selected point")
        bond = model["activeContainerRegistrantBond"]
        require(isinstance(bond, str) and ":" in bond, "no active registrant")
        tx, idx = bond.split(":", 1)
        require(digest64(tx) and idx.isdigit() and str(int(idx)) == idx and int(idx) < 2**32, "bad registrant")
        f = peer.call("getPalwProducerFacts", dict(classId=ref["classId"], withBond=True,
                                                   bondTransactionId=tx, bondIndex=int(idx)))
        locks = f["lockedBondOutpoints"]
        require(f["available"] is f["bondKnown"] is True and f["chainPoint"] == cp["block"]
                and uint(f["daaScore"]) and f["daaScore"] == cp["virtualDaa"] and f["classId"] == ref["classId"]
                and f["artifactRoot"] == ref["artifactRoot"] and isinstance(locks, list) and bond in locks
                and all(isinstance(k, str) for k in locks),
                "unmatched registrant facts")
        key = bytes.fromhex(f["bondRegisteredPubkey"])
        require(len(key) == 2592 and key.hex() == f["bondRegisteredPubkey"], "invalid registered public key")
        return status, blake2b(key, key=b"kaspa-pq-v2/address/mldsa87").digest(), set(locks)
    status, payload, locks = facts()
    summary = inspect_outputs(peer, registrant_address(payload), "000076c440"+payload.hex()+"88a6", locks, cp, pricing=pricing)
    require((status, payload, locks) == facts(), "changed registrant facts")
    return dict(summary, model=ref["classId"], binding=status["model"]["containerBinding"],
                activeBondSha256=digest(status["model"]["activeContainerRegistrantBond"]),
                publicKeyDigestSha256=digest(payload.hex()))


def sample(peer, refs, *, pricing=None):
    def pin():
        who = identity(peer)
        require(all(who[k] == v for k, v in IDENTITY.items()), "different public profile")
        dag = peer.call("getBlockDagInfo")
        require(dag["network"] == "testnet-12", "different network")
        p = selected(peer, dag["sink"])
        score = dag["virtualDaaScore"]
        require(uint(score) and score >= p["daa"], "invalid virtual score")
        return who, dict(p, virtualDaa=score, nowDaa=max(score, p["daa"]+1))
    start = time.time_ns()
    who, cp = pin()
    committee = read_admission(peer, "", cp)
    require(committee["status"] == "observed", "no committee observation")
    table = read_classes(peer, cp)
    rows = []
    for ref in refs:
        model = ref["classId"]
        reg = registration(table, model, cp)
        adm = read_admission(peer, model, cp)
        require(reg["status"] == adm["status"] == "observed" and reg["artifactRoot"] == ref["artifactRoot"]
                and all(adm[k] == v for k, v in committee.items()), "different committee or model")
        m = adm["model"]
        require(m["registeredTirInventoryRoot"] in (None, reg["artifactRoot"]) and type(m["marketExists"]) is bool
                and uint(m["selectedAllocationEpoch"]) and (m["selectedEpochAllocation"] is None
                or selected_economics(m, cp) == "observed"), "missing market or inventory mismatch")
        rows.append(dict(name=ref["label"], model=model, status=reg["classStatus"], recoveryOnly=model == BASE,
                         authorized=m["authorized"], miningAuthorized=m["miningAuthorized"], effectiveYes=m["effectiveAdmissionYes"],
                         stopped=m["stopped"], marketExists=m["marketExists"], allocation=m["selectedEpochAllocation"],
                         allocationEpoch=m["selectedAllocationEpoch"], bound=m["containerBinding"] is not None,
                         hasTir=m["registeredTirInventoryRoot"] is not None))
    ref, = (r for r in refs if r["label"] == "SmolLM2-135M")
    diagnostic = registrant(peer, cp, ref, pricing=pricing)
    require(committee == read_admission(peer, "", cp) and (who, cp) == pin(), "moved observation")
    return dict(start=start, end=time.time_ns(), who=who, result=dict(point=cp, models=rows, registrant=diagnostic,
                 commonAdmissionActive=committee["commonAdmissionActive"], authorityEnrolled=committee["authorityEnrolled"]))


def summarize(rows):
    require(len(rows) in (3, 4) and len({r["who"]["peer"] for r in rows}) == len(rows)
            and max(r["start"] for r in rows) <= min(r["end"] for r in rows)
            and len({digest(r["result"]) for r in rows}) == 1, "non-overlapping or different peer views")
    def utc(stamp):
        return datetime.fromtimestamp(stamp / 1e9, timezone.utc).isoformat()
    return dict(rows[0]["result"], observedFrom=utc(min(r["start"] for r in rows)),
                observedUntil=utc(max(r["end"] for r in rows)), peers=len(rows), captureSha256=digest(rows), diagnosticOnly=True,
                spendabilityProven=False, feeInputSelected=False, signingAuthorized=False,
                enrollmentEligibilityProven=False, parentCarriageVerified=False)


def collect(peers):
    refs = json.loads(REFERENCE.read_bytes())["classes"]
    expected_ids([r["classId"] for r in refs])
    with ThreadPoolExecutor(4) as pool:
        return list(pool.map(lambda peer: sample(peer, refs), peers))


if __name__ == "__main__":
    ports = list(map(int, sys.argv[1:]))
    require(len(ports) in (3, 4) and len(set(ports)) == len(ports), "expected three or four distinct ports")
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc(port=p, timeout=35))) for p in ports]
        print(json.dumps(summarize(collect(peers)), indent=2))
