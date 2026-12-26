"""Review the ordinary TB1 committee and five previously named outputs without signing."""
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
import json
from pathlib import Path
import time

from smol_admission_carriers import CONSENT_FEE_INPUT, point
from tb1_initial_funding import funding, pinned_json
from testnet12_mad2_capacity import inventory
from testnet12_mad2_funding import service_points
from testnet12_paid_producer import _pin
from testnet12_public_fence_observe import candidate_summary, pinned_document, read_view
from testnet12_public_fence_preflight import IDENTITY, OLD_CUT, require, uint
from testnet12_registrant_observation import digest, index, MATURITY_DAA


def sources():
    plan = pinned_document("testnet12-tb1-predecessor-public.json",
                           "324b91c4b6117adfd9e7310c2e30d5f4c1cb7d514e0bb174eb502167d7946380")
    roster = pinned_document("testnet12-tb1-successor-public/candidate-bindings.json",
                             "232d7121f9c9b378747583e8e104f632a63bb19a039f85c48e8bb1fa7e5ee841")
    fees = pinned_json("testnet12-tb1-initial-fee-candidates.json",
                       "948d0a93ce6ce51e41d79dfd8da3bb45b1204037cb91ec2e7eafd153cb27eba8")
    owners = pinned_json("testnet12-tb1-successor-public/bond-owner-review.json",
                         "669db8463a326043a1c25e6187bedc1217ec640d47c48a0e8294f3d3e240e0ee")
    seats = [point(s) for s in roster["seats"]]
    require(set(seats) == set(service_points(OLD_CUT)), "different provisional service seats")
    inputs = [r["outpoint"] for r in fees["transactions"]]
    require(len(set(inputs)) == len(inputs) == 5 and not set(inputs).intersection(seats+[CONSENT_FEE_INPUT]),
            "repeated or conflicting fee candidate")
    return plan, roster, fees, owners


def sample(peer, *, identity=IDENTITY):
    plan, roster, fees, owners = sources()
    start = time.time_ns()
    who, cp, parents = _pin(peer, identity)
    tb = read_view(peer, "tb1-committee", plan["planBorshHex"])
    pool = candidate_summary(inventory(peer, cp, 100000000), cp["block"], 100000000, roster)
    inputs = [r["outpoint"] for r in fees["transactions"]]
    locks = peer.call("getPalwProducerFacts", dict(classId="", bondTransactionId="", bondIndex=0, withBond=False))
    require(locks["available"] is True and locks["chainPoint"] == cp["block"]
            and uint(locks["daaScore"]) and locks["daaScore"] == cp["virtualDaa"], "lock read moved")
    coins = peer.call("getPalwAcceptanceReads", dict(reserveBlocks=[], outpoints=inputs))
    require(coins["available"] is True and coins["sink"] == cp["block"]
            and coins["virtualDaa"] == cp["virtualDaa"], "coin read moved")
    addresses = {"000076c440"+o["ownerAddressPayload"]+"88a6": o["derivedAddress"] for o in owners["candidates"]}
    statuses, cache = [], {}
    for r, coin in zip(fees["transactions"], coins["outpoints"], strict=True):
        f = funding(r["stage"], "")
        key = r["outpoint"]
        require(coin["outpoint"] == key == point(f["point"]), "wrong outpoint")
        script = f["output"]["scriptPublicKey"]
        held = peer.call("getStakeBond", dict(bondOutpoint=key))["available"]
        if script not in cache:
            cache[script] = index(peer, addresses[script], script)
        listed, spent = cache[script]
        u = listed.get(key)
        matches = (coin["present"] and coin["amount"] == f["output"]["value"]
                   and coin["blockDaaScore"] == f["accepting_daa"]
                   and format(coin["scriptVersion"], "04x")+coin["scriptHex"] == script)
        require((u is not None) == coin["present"] and (not u or (
            u["amount"] == coin["amount"] and u["blockDaaScore"] == coin["blockDaaScore"]
            and u["isCoinbase"] is coin["isCoinbase"])), "different index")
        statuses.append(dict(stage=r["stage"], matches=matches, feeCapSompi=f["fee_cap"],
                             palwLocked=key in locks["lockedBondOutpoints"], stake=held, memPool=key in spent,
                             mature=coin["present"] and (not coin["isCoinbase"] or coin["blockDaaScore"]+MATURITY_DAA <= cp["daa"])))
    require(read_view(peer, "tb1-committee", plan["planBorshHex"]) == tb
            and _pin(peer, identity) == (who, cp, parents), "changed pin")
    return dict(who=who, start=start, end=time.time_ns(), data=dict(cp=cp, view=tb, pool=pool, fees=statuses,
                                                                    virtualParents=sorted(parents)))


def summarize(rows, *, identity=IDENTITY):
    plan, roster, fees, owners = sources()
    require(len(rows) in (3, 4) and len({r["who"]["peer"] for r in rows}) == len(rows)
            and all(all(r["who"][k] == v for k, v in identity.items()) and uint(r["who"]["importEpoch"])
                    and uint(r["start"]) and uint(r["end"]) for r in rows)
            and max(r["start"] for r in rows) <= min(r["end"] for r in rows)
            and len({digest(r["data"]) for r in rows}) == 1, "different peer views")
    d = rows[0]["data"]
    cp, t, pool = d["cp"], d["view"], d["pool"]
    require(t["kind"] == "palwTb1Committee" and t["network"] == "testnet-12"
            and t["selectedTip"] == cp["block"] and t["selectedTipBlueScore"] == cp["blue"]
            and t["nowDaa"] == cp["daa"] and t["timingInput"] == "verified_plan"
            and t["tb1BootstrapPlanId"] == plan["planId"] and t["committeeSize"] == 4 and t["faultToleranceF"] == 1
            and t["signatureAlgorithm"] == "ML-DSA-87" and t["commonRolesActivationDaa"] == OLD_CUT,
            "wrong committee contract")
    require(t["initialRecovery"] == {"state": "absent"} and t["bootstrapPreparation"] == {"state": "absent", "block": None}
            and t["timing"]["preparationWindowAtTip"] == t["timing"]["execReleaseWindowAtTip"] == "expired",
            "recheck current recovery state")
    require(pool["active"] is True and sorted(pool["matchingProvisionalSeats"]) == [0, 1, 2, 3]
            and uint(pool["seats"]) and pool["seats"] >= 4, "cohort no longer in common inventory")
    for expected, actual in zip(fees["transactions"], d["fees"], strict=True):
        require(actual["stage"] == expected["stage"] and actual["feeCapSompi"] == expected["feeCapSompi"]
                and actual["matches"] is actual["mature"] is True
                and actual["stake"] is actual["palwLocked"] is actual["memPool"] is False, "fee candidate changed or locked")
    reg = Path(__file__).resolve().parents[2] / "docs/evidence/palw/testnet12-fence-30835-rc1/registrant-291.json"
    earlier = json.loads(reg.read_bytes())["registrant"]["publicKeyDigestSha256"]
    require(all(digest(x["ownerAddressPayload"]) != earlier for x in owners["candidates"]), "check possible fee reuse")

    def utc(stamp):
        return datetime.fromtimestamp(stamp/1e9, timezone.utc).isoformat()

    return dict(observedFrom=utc(min(r["start"] for r in rows)), observedUntil=utc(max(r["end"] for r in rows)),
                captureSha256=digest(rows), peers=len(rows), point=cp, committee=t, pool=pool, exposureSompi=100000000,
                sameProvisionalBondsAsMad2=True, feeChecks=d["fees"], priorTotalFeeCapSompi=fees["totalFeeCapSompi"],
                distinctFromConsentInput=True, distinctFromEarlier135MOwnerScript=True, diagnosticOnly=True,
                spendingAuthorized=False, reservationMade=False, signingAuthorized=False, recoveryVerified=False)


def collect(peers):
    require(len(peers) in (3, 4), "invalid fleet")
    with ThreadPoolExecutor(len(peers)) as pool:
        return summarize(list(pool.map(sample, peers)))
