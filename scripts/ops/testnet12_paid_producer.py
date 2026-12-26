"""Read-only pre-enrollment testnet-12 SmolLM2 observations. No role assignment or spending."""
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
import json
import time

from misaka_wrpc_json import WsRpcError
from palw_fleet_pin import identity, selected
from testnet12_mad2_capacity import amount, inventory, point, reference
from testnet12_mad2_funding import service_points
from testnet12_public_fence_observe import admission_read, candidate_summary
from testnet12_public_fence_preflight import IDENTITY, OLD_CUT, digest64, require, uint, unique_object
from testnet12_registrant_observation import REFERENCE, digest
from smol_admission_carriers import CLASS, CONTAINER, INVENTORY, REGISTRANT_BOND
from testnet12_mad2_reservation import BINDING

SMALL = "SmolLM2-135M"
LARGE = "SmolLM2-1.7B-Instruct"


def producer_reference(label):
    if label == SMALL:
        return reference()
    require(label == LARGE, "unsupported producer reference")
    item, = (r for r in json.loads(REFERENCE.read_bytes(), object_pairs_hook=unique_object)["classes"]
             if r["label"] == label)
    # The registry snapshot predates the public 1.7B container binding.
    evidence = REFERENCE.parent.parent/"testnet12-fence-30835-rc1"/"mad2-seats-binding-321.json"
    receipt = json.loads(evidence.read_bytes(), object_pairs_hook=unique_object)["bindingReceipt"]
    transition = receipt["bindingTransition"]
    require(item["classId"] == CLASS == receipt["model"] and item["artifactRoot"] == INVENTORY
            and item["containerBinding"] is None and receipt["transactionId"] == BINDING
            and receipt["container"] == CONTAINER and transition["uniqueBindingOrigin"] is True
            and transition["boundDaa"] == receipt["acceptingDaa"] == 31891, "different public binding")
    return dict(item, containerBinding=dict(containerRoot=CONTAINER, boundDaa=receipt["acceptingDaa"]))


def _virtual_parents(sink, parents):
    # A merge can change the candidate while the selected sink stays put.
    require(isinstance(parents, list) and sink in parents and all(map(digest64, parents))
            and len(set(parents)) == len(parents), "invalid virtual parent set")
    return sorted(parents)


def _pin(peer, profile=IDENTITY):
    who = identity(peer)
    require(all(who[k] == v for k, v in profile.items()), "different network profile")
    require(uint(who["importEpoch"]), "invalid import epoch")
    dag = peer.call("getBlockDagInfo")
    parents = _virtual_parents(dag["sink"], dag.get("virtualParentHashes"))
    cp = selected(peer, dag["sink"])
    score = dag["virtualDaaScore"]
    require(dag["network"] == "testnet-12" and uint(score) and score >= cp["daa"], "wrong virtual point")
    return who, dict(cp, virtualDaa=score, nowDaa=max(score, cp["daa"]+1)), parents


def _view(peer, name, key):
    reply = peer.call("getPalwFenceSchedule", dict(view=name, key=key))
    require(reply["available"] is reply["found"] is True, "missing capital view")
    row = json.loads(reply["viewJson"], object_pairs_hook=unique_object)
    require(uint(reply["nowDaa"]) and uint(row["nowDaa"]) and reply["nowDaa"] == row["nowDaa"], "changed capital clock")
    return row


def sample(peer, label=SMALL):
    ref = producer_reference(label)
    start = time.time_ns()
    who, cp, parents = _pin(peer)
    model = ref["classId"]
    admission = admission_read(peer, model, binding=True)
    owner = admission["model"]["activeContainerRegistrantBond"]
    pool = inventory(peer, cp, 1)
    bonds = sorted({point(s) for s in pool["seats"]} | {owner})
    coins = peer.call("getPalwAcceptanceReads", dict(reserveBlocks=[], outpoints=bonds))
    allocation = _view(peer, "model-allocation", "")
    facts = []
    for bond in bonds:
        tx, index = bond.split(":")
        f = peer.call("getPalwProducerFacts", dict(classId=model, withBond=True,
                      bondTransactionId=tx, bondIndex=int(index)))
        require(f["chainPoint"] == cp["block"] and f["daaScore"] == cp["virtualDaa"], "producer point moved")
        key = bytes.fromhex(f["bondRegisteredPubkey"])
        require(len(key) == 2592 and key.hex() == f["bondRegisteredPubkey"], "wrong producer key")
        facts.append(dict(bond=bond, keyDigest=digest(key.hex()), locked=bond in f["lockedBondOutpoints"],
                          capital=_view(peer, "capital-assignment", bond), **{k: f[k] for k in (
                              "available", "classId", "artifactRoot", "chainPoint", "daaScore", "bondOperatorId",
                              "bondKnown", "bondCollateral", "bondClaimExposure", "bondCommitted", "bondAccuserExposure",
                              "bondExposureCeiling", "bondProducerFloorShortfall", "notReadyReason", "isBaseClass")}))
    probes = [inventory(peer, cp, n) for n in sorted({amount(f["bondClaimExposure"]) for f in facts})]
    require(admission_read(peer, model, binding=True) == admission and _pin(peer) == (who, cp, parents),
            "changed tip, identity, admission or import")
    return dict(start=start, end=time.time_ns(), who=who, data=dict(cp=cp, parents=parents, admission=admission,
                pool=pool, facts=facts, probes=probes, coins=coins, allocation=allocation))


def collect(peers, *, label=SMALL):
    require(len(peers) in (3, 4), "expected three or four observers")
    # A publication between bond reads invalidates the entire observation.
    # Retry only a complete response explicitly requesting a new snapshot.
    # Drain all peers first so a concurrent permanent failure is never masked.
    with ThreadPoolExecutor(len(peers)) as pool:
        for attempt in range(3):
            futures = [pool.submit(sample, peer, label) for peer in peers]
            retry = None
            rows = []
            for future in futures:
                try:
                    rows.append(future.result())
                except WsRpcError as exc:
                    if (exc.method != "getPalwProducerFacts" or not isinstance(exc.error, dict)
                            or exc.error.get("message") != "inconsistent PALW producer snapshot, retry the request"):
                        raise
                    retry = exc
            if retry is None:
                return rows
            if attempt == 2:
                raise retry
            time.sleep(0.25 * (attempt + 1))


def _seats(pool, cp, exposure):
    summary = candidate_summary(pool, cp["block"], exposure, dict(seats=[]))
    require(summary["active"], "inactive common inventory")
    result = {point(s): s["operator"] for s in pool["seats"]}
    require(len(result) == len(set(result.values())) == summary["seats"] and all(map(digest64, result.values())),
            "duplicate or invalid common operator")
    return result


def summarize(rows, *, label=SMALL):
    """An exact check for the pre-enrollment, unassigned state only."""
    require(len(rows) in (3, 4) and len({r["who"]["peer"] for r in rows}) == len(rows)
            and all(r["who"]["peer"] and uint(r["who"]["importEpoch"])
                    and all(r["who"][k] == v for k, v in IDENTITY.items())
                    and uint(r["start"]) and uint(r["end"]) for r in rows)
            and max(r["start"] for r in rows) <= min(r["end"] for r in rows)
            and len({digest(r["data"]) for r in rows}) == 1, "different or disjoint observations")
    ref = producer_reference(label)
    data = rows[0]["data"]
    cp, adm, m = data["cp"], data["admission"], ref["classId"]
    _virtual_parents(cp["block"], data.get("parents"))
    require(digest64(cp["block"]) and uint(cp["daa"]) and uint(cp["virtualDaa"]) and cp["virtualDaa"] >= cp["daa"]
            and uint(cp["nowDaa"]) and cp["nowDaa"] == max(cp["virtualDaa"], cp["daa"]+1)
            and adm["kind"] == "palwMad2Admission" and adm["selectedBlock"] == cp["block"]
            and adm["selectedDaa"] == cp["daa"] and adm["nowDaa"] == cp["nowDaa"]
            and adm["authorityEnrolled"] is False and adm["authority"] is None, "changed point or authority")
    model = adm["model"]
    owner = model["activeContainerRegistrantBond"]
    require(model["model"] == m and model["effectiveAdmissionYes"] is None and model["miningAuthorized"] is False
            and model["registeredTirInventoryRoot"] == ref["artifactRoot"]
            and model["containerBinding"] == ref["containerBinding"] and ref["containerBinding"] is not None,
            "changed registration or admission")
    tx, index = owner.split(":")
    require(digest64(tx) and str(int(index)) == index and 0 <= int(index) < 2**32, "invalid registrant")
    inventory1 = _seats(data["pool"], cp, 1)
    facts = data["facts"]
    bonds = sorted(set(inventory1) | {owner})
    require([f["bond"] for f in facts] == bonds and (owner in inventory1) == (label == LARGE)
            and (label != LARGE or owner == REGISTRANT_BOND), "changed bond set")
    exposures = sorted({amount(f["bondClaimExposure"]) for f in facts})
    require(len(exposures) == 1 and exposures[0] > 0 and len(data["probes"]) == 1, "unexpected direct exposure")
    funded = _seats(data["probes"][0], cp, exposures[0])
    require(funded == inventory1, "inventory differs at the direct exposure")
    reads = data["coins"]
    require(reads["available"] is True and reads["sink"] == cp["block"] and reads["virtualDaa"] == cp["virtualDaa"]
            and not reads["reserveBalances"] and [x["outpoint"] for x in reads["outpoints"]] == bonds,
            "incomplete UTXO read")
    a = data["allocation"]
    require(a["version"] == 1 and a["kind"] == "palwModelAllocation" and a["tipBlock"] == cp["block"]
            and a["nowDaa"] == cp["nowDaa"] and a["engine"] is True and a["fence"]["status"] == "active"
            and a["allocationRollPending"] is False and a["epoch"]["index"] == a["fence"]["allocationEpoch"]
            and a["epoch"]["startDaa"] <= cp["daa"] <= cp["nowDaa"] < a["nextAllocationEpochDaa"]
            and a["modelCount"] == 0 and a["truncated"] is False and a["models"] == []
            and amount(a["epoch"]["sumA"]) == 0, "changed allocation")
    services = set(service_points(OLD_CUT))
    other = []
    reason = ("the model registry admits no new claim of this class now [class " + m +
              " has no common model mining authorization: MAD2 authority is not enrolled at the selected parent]")
    shortfall = 0
    for f, coin in zip(facts, reads["outpoints"], strict=True):
        bond = f["bond"]
        cap = f["capital"]
        require(f["chainPoint"] == cp["block"] and f["daaScore"] == cp["virtualDaa"]
                and f["available"] is f["bondKnown"] is f["locked"] is True and f["isBaseClass"] is False
                and f["classId"] == m and f["artifactRoot"] == ref["artifactRoot"]
                and digest64(f["bondOperatorId"]) and uint(f["bondCollateral"]) and f["bondCollateral"] > 0
                and uint(f["bondProducerFloorShortfall"]) and coin["present"] is True
                and uint(coin["amount"]) and coin["amount"] >= f["bondCollateral"], "inconsistent producer or collateral")
        require(cap["version"] == 1 and cap["kind"] == "palwCapitalAssignment" and cap["bond"] == bond
                and cap["tipBlock"] == cp["block"] and cap["nowDaa"] == cp["nowDaa"] and cap["fence"] == a["fence"]
                and cap["bondActive"] is True and cap["assigned"] is False
                and all(cap[k] is None for k in ("effective", "pending", "pendingPromotionEpoch", "pendingPromotionDaa",
                                                 "pendingSinceEpoch", "sequence")), "changed assignment")
        if bond == owner and label == SMALL:
            require(f["bondProducerFloorShortfall"] > 0
                    and f["notReadyReason"] == "the bond's posted collateral is below the producer floor",
                    "registrant changed")
            shortfall = f["bondProducerFloorShortfall"]
            continue
        require(funded[bond] == f["bondOperatorId"] and f["bondProducerFloorShortfall"] == 0
                and f["notReadyReason"] == reason, "unexpected producer hold")
        if bond not in services and bond != owner:
            other.append(f)
    excluded = [f for f in facts if f["bond"] in services or f["bond"] == owner]
    keys = {f["keyDigest"] for f in excluded}
    operators = {f["bondOperatorId"] for f in excluded}
    separate = [f for f in other if f["keyDigest"] not in keys and f["bondOperatorId"] not in operators]
    require(owner not in services and services.issubset(funded) and len(separate) > 0, "missing committee comparison or other bonds")

    def utc(stamp):
        return datetime.fromtimestamp(stamp / 1e9, timezone.utc).isoformat()

    return dict(label=label, registrantInPool=owner in funded, observedFrom=utc(min(r["start"] for r in rows)), observedUntil=utc(max(r["end"] for r in rows)),
                peers=len(rows), captureSha256=digest(rows), point=cp, model=m, registeredTir=ref["artifactRoot"],
                directAttemptExposureSompi=exposures[0], commonCandidatesAtExposure=len(funded),
                unspentCoveringCollateral=len(facts), registeredOwnerShortfallSompi=shortfall,
                waitingForAuthority=len(funded), committeeBondsInPool=len(services), otherBonds=len(other),
                otherBondsWithSeparateOwnerAndOperator=len(separate), distinctOtherOwnerKeys=len({f["keyDigest"] for f in separate}),
                allocationEpoch=a["epoch"]["index"], nextEpochDaa=a["nextAllocationEpochDaa"],
                activeAssignmentsAmongObserved=0, pendingAssignmentsAmongObserved=0, readyNow=0,
                diagnosticOnly=True, signingAuthorized=False, operatorIndependenceVerified=False)


def confirm(peers, rows, out, *, label=SMALL):
    """Open the exact earlier sink using the next selected child. Retry if the child is pending."""
    from palw_devnet_spent import pinned_carriage
    summarize(rows, label=label)
    require(len(peers) == len(rows), "observer count mismatch")
    cp = rows[0]["data"]["cp"]

    def one(pair):
        i, peer = pair
        who = identity(peer)
        require(who == rows[i]["who"], "observer or import epoch changed")
        parent = selected(peer, cp["block"])
        require(all(cp[k] == v for k, v in parent.items()), "pinned point changed")
        tip = peer.call("getBlockDagInfo")["sink"]
        if tip == cp["block"]:
            return None
        for _ in range(64):
            child = selected(peer, tip)
            if child["parent"] == cp["block"]:
                break
            tip = child["parent"]
        else:
            raise ValueError("selected point outside confirmation range")

        def header(x):
            return peer.call("getBlock", dict(hash=x["block"], includeTransactions=False))["block"]["header"]

        filename = f"car{i}-{time.time_ns()}.bin"
        with (out / filename).open("xb") as f:
            car = pinned_carriage(peer, child["block"], f)
        pair = dict(header=header(parent), child=header(child), carriage=car)
        require(car["parent"] == cp["block"] and car["root"] == child["palwCommitment"]
                and selected(peer, child["block"]) == child and identity(peer) == who,
                "changed selection or imported state")
        return pair, filename

    with ThreadPoolExecutor(len(peers)) as pool:
        captures = list(pool.map(one, enumerate(peers)))
    if not all(captures):
        return False
    require(len({digest(c[0]) for c in captures}) == 1, "different confirmation points")
    with (out / "native.json").open("x") as f:
        json.dump(dict(captures[0][0], sample=rows[0]["data"], files=[c[1] for c in captures]), f, allow_nan=False)
    return True
