"""Measure the four pinned bonds at one ordinary T12 selected point without reserving them.

Producer facts use virtual DAA, the candidate list uses selected DAA and bond
detail uses the next-block clock. The inventory measures selected-state eligibility only. It cannot
guarantee a later MAD2 enrollment or permission.
"""
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
from datetime import datetime, timezone
import json
import re
import sys
import time

from testnet12_public_fence_observe import WsRpc, candidate_summary, TB1_UNAVAILABLE
from testnet12_public_fence_preflight import IDENTITY, OLD_CUT, digest64, require, uint, unique_object
from testnet12_registrant_observation import REFERENCE, digest
from testnet12_mad2_funding import capture, review, service_points, SEAT_PRINCIPAL
from smol_admission_carriers import point
from palw_fleet_pin import identity, selected


def amount(raw):
    require(isinstance(raw, str) and re.fullmatch(r"0|[1-9][0-9]{0,38}", raw)
            and int(raw) < 2**128, "bad decimal exposure")
    return int(raw)


def estimate(fact):
    # palw_rcore_work_room_of_ceiling_v1's unsplit term at the producer clock.
    # The off-ceiling adjustment and the fold's own clocks are not in this RPC.
    c, limit = fact["bondCollateral"], amount(fact["bondExposureCeiling"])
    held, accuser = amount(fact["bondCommitted"]), amount(fact["bondAccuserExposure"])
    require(uint(c) and c > 0 and limit == c//2, "unexpected producer ceiling")
    return max(0, min(limit-held, c-held-accuser))


def thresholds(facts):
    levels = {SEAT_PRINCIPAL}
    for fact in facts:
        room = estimate(fact)
        if room:
            levels.add(room)
        levels.add(room+1)
    return sorted(levels)


def inventory(peer, cp, exposure):
    reply = peer.call("getPalwFenceSchedule", dict(view="tb1-common-candidates",
                      key=f"{cp['block']}/{exposure}/4096"))
    require(reply["available"] is reply["found"] is True and uint(reply["nowDaa"])
            and reply["nowDaa"] == cp["daa"], "wrong inventory clock")
    return json.loads(reply["viewJson"], object_pairs_hook=unique_object)


def reference():
    ref, = (r for r in json.loads(REFERENCE.read_bytes())["classes"] if r["label"] == "SmolLM2-135M")
    return ref


def sample(peer):
    def pin():
        who = identity(peer)
        require(all(who[k] == v for k, v in IDENTITY.items()), "unexpected ordinary profile")
        dag = peer.call("getBlockDagInfo")
        cp = selected(peer, dag["sink"])
        require(dag["network"] == "testnet-12" and uint(dag["virtualDaaScore"])
                and dag["virtualDaaScore"] >= cp["daa"], "wrong virtual clock")
        return who, dict(cp, virtualDaa=dag["virtualDaaScore"]), dag["virtualParentHashes"]

    start = time.time_ns()
    who, cp, parents = pin()
    facts = []
    ref = reference()
    for bond in service_points(OLD_CUT):
        tx, index = bond.split(":")
        f = peer.call("getPalwProducerFacts", dict(classId=ref["classId"], withBond=True,
                                                   bondTransactionId=tx, bondIndex=int(index)))
        require(f["available"] is f["bondKnown"] is True and f["classId"] == ref["classId"]
                and f["artifactRoot"] == ref["artifactRoot"] and bond in f["lockedBondOutpoints"],
                "unavailable service facts")
        key = bytes.fromhex(f["bondRegisteredPubkey"])
        require(len(key) == 2592 and key.hex() == f["bondRegisteredPubkey"], "invalid owner key")
        facts.append(dict(bond=bond, publicKeyDigest=digest(key.hex()), **{k: f[k] for k in (
            "chainPoint", "daaScore", "bondOperatorId", "bondCollateral", "bondExposureCeiling",
            "bondCommitted", "bondAccuserExposure")}))
    pools = {n: inventory(peer, cp, n) for n in thresholds(facts)}
    inputs = capture(peer, pools.pop(SEAT_PRINCIPAL), OLD_CUT, details=True)
    require(pin() == (who, cp, parents), "changed tip or import generation")
    return dict(start=start, end=time.time_ns(), who=who,
                data=dict(cp=cp, facts=facts, inputs=inputs, probes=list(pools.values())))


def summarize(rows):
    require(len(rows) in (3, 4) and len({r["who"]["peer"] for r in rows}) == len(rows)
            and all(all(r["who"][k] == v for k, v in IDENTITY.items()) and uint(r["who"]["importEpoch"])
                    and uint(r["start"]) and uint(r["end"]) for r in rows)
            and max(r["start"] for r in rows) <= min(r["end"] for r in rows)
            and len({digest(r["data"]) for r in rows}) == 1, "different or disjoint observations")
    data = rows[0]["data"]
    cp, facts, inputs = data["cp"], data["facts"], data["inputs"]
    require(digest64(cp["block"]) and uint(cp["daa"]) and uint(cp["virtualDaa"])
            and cp["virtualDaa"] >= cp["daa"] and len(facts) == 4, "invalid selected point")
    pools = [inputs["pool"], *data["probes"]]
    levels = thresholds(facts)
    require(sorted(p["exposureSompi"] for p in pools) == levels, "missing or duplicate exposure probe")
    inventory_at = {}
    owners = {}
    for pool in pools:
        n = pool["exposureSompi"]
        entry = candidate_summary(pool, cp["block"], n, dict(seats=[]))
        require(entry["active"], "inactive common inventory")
        by_bond, seen = {}, set()
        for seat in pool["seats"]:
            bond, operator = point(seat), seat["operator"]
            require(digest64(operator) and bond not in by_bond and operator not in seen
                    and owners.setdefault(bond, operator) == operator, "ambiguous inventory identity")
            by_bond[bond] = operator
            seen.add(operator)
        inventory_at[n] = by_bond
    require("bondDetails" in inputs, "missing bond details")
    reasons = []
    base = candidate_summary(inputs["pool"], cp["block"], SEAT_PRINCIPAL, dict(seats=[]))
    funding = review(inputs, base, cp, cp["virtualDaa"], OLD_CUT, reasons)
    require(all(isinstance(f["publicKeyDigest"], str) and re.fullmatch("[0-9a-f]{64}", f["publicKeyDigest"])
                for f in facts) and len({f["publicKeyDigest"] for f in facts}) == 4, "missing or reused owner key")
    seats = []
    for fact, slot in zip(facts, funding["seats"], strict=True):
        bond = slot["outpoint"]
        operator = slot["operator"]
        require(fact["bond"] == bond and fact["chainPoint"] == cp["block"]
                and uint(fact["daaScore"]) and fact["daaScore"] == cp["virtualDaa"]
                and fact["bondOperatorId"] == operator == owners.get(bond, operator)
                and fact["bondCollateral"] == slot["collateralSompi"], "inconsistent service bond views")
        n = estimate(fact)
        observed = [t for t in levels if inventory_at[t].get(bond) == operator]
        seats.append(dict(slot=slot["slot"], collateralSompi=slot["collateralSompi"],
                          committedSompi=amount(fact["bondCommitted"]), accuserSompi=amount(fact["bondAccuserExposure"]),
                          unsplitEstimateSompi=n, observedAtSompi=observed,
                          matchesRequiredAmount=SEAT_PRINCIPAL in observed, matchesEstimate=n in observed,
                          matchesOneAboveEstimate=(n+1) in observed))
    def utc(stamp):
        return datetime.fromtimestamp(stamp / 1e9, timezone.utc).isoformat()
    return dict(peers=len(rows), point=cp, observedFrom=utc(min(r["start"] for r in rows)),
                observedUntil=utc(max(r["end"] for r in rows)), captureSha256=digest(rows),
                serviceManifestSha256=funding["manifestSha256"], requiredPerSeatSompi=SEAT_PRINCIPAL,
                requiredTotalSompi=funding["requiredTotalSompi"], thresholdsSompi=levels, seats=seats,
                commonMatchesAtPrincipal=sum(s["matchesRequiredAmount"] for s in seats), reasons=reasons,
                diagnosticOnly=True, enrollmentEligibilityProven=False, ownerConsentConfirmed=False,
                signingAuthorized=False, reservationMadeByProbe=False)


def reconcile(rows, views, samples):
    """Compare all four owner keys to the earlier child-authenticated bond rows."""
    from testnet12_registration_routes import replay
    report = summarize(rows)
    prior = replay(views, samples)["parent"]
    require(report["point"]["blue"] > prior["blue"] and report["point"]["daa"] >= prior["daa"],
            "invalid historical comparison")
    bonds = {bytes(x["key"]): bytes(x["value"]) for x in samples[0]["proofs"]["bonds"]["rows"]}
    for f in rows[0]["data"]["facts"]:
        tx, index = f["bond"].split(":")
        value = bonds.get(bytes.fromhex(tx) + int(index).to_bytes(4, "little"), b"")
        require(len(value) == 2945 and int.from_bytes(value[:4], "little") == 2592
                and digest(value[4:2596].hex()) == f["publicKeyDigest"]
                and value[2596:2660].hex() == f["bondOperatorId"], "historical owner identity changed")
    return dict(report, historicalParent=prior, matchedHistoricalOwners=4)


def collect(peers):
    require(len(peers) in (3, 4), "expected three or four peers")
    # A stale inventory invalidates every peer in this attempt. Preserve
    # unrelated errors even when a second peer also lost its selected tip.
    for attempt in (1, 2):
        rows = []
        with ThreadPoolExecutor(len(peers)) as pool:
            futures = [pool.submit(sample, peer) for peer in peers]
            for future in futures:
                try:
                    rows.append(future.result())
                except RuntimeError as exc:
                    if str(exc) != TB1_UNAVAILABLE:
                        raise
        if len(rows) == len(peers):
            return dict(summarize(rows), candidateReadAttempts=attempt)
    raise RuntimeError(TB1_UNAVAILABLE)


if __name__ == "__main__":
    ports = list(map(int, sys.argv[1:]))
    require(len(ports) in (3, 4) and len(set(ports)) == len(ports)
            and all(0 < p < 65536 for p in ports), "invalid diagnostic ports")
    with ExitStack() as stack:
        readers = [stack.enter_context(closing(WsRpc(port=p, timeout=40))) for p in ports]
        print(json.dumps(collect(readers), indent=2))
