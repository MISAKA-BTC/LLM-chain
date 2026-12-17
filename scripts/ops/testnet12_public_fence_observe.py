"""Collect one consistent, read-only four-node T12 diagnostic through local wRPC ports."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
from hashlib import blake2b, sha256, sha3_512
import json
from pathlib import Path
import sys

import testnet12_public_fence_preflight as gate
import smol_admission_carriers as smol

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts/drills"))
from misaka_wrpc_json import WsRpc
from paid_devnet_resume import read_view, read_committed_court_rows
from palw_fleet_pin import observe, selected


def pinned_document(name, expected):
    data = (ROOT / "docs/evidence/palw" / name).read_bytes()
    gate.require(sha256(data).hexdigest() == expected, "changed_public_input")
    return json.loads(data, object_pairs_hook=gate.unique_object)


def committed_parent(rows):
    """Decode the public opening only. The exact native CLI still owns admission."""
    current = rows.get(b"TB1/common-handover-current/v1")
    info = dict(count=len(rows), round=None)
    if current is None:
        return info
    gate.require(len(current) == 64 and any(current), "invalid_round")
    record = rows[b"TB1/common-handover/v1/" + current]
    gate.require(len(record) > 264, "short_handover")
    freeze = rows.get(b"TB1CRF01" + current)
    selected = rows.get(b"TB1CRA01" + current)
    info.update(round=current.hex(), epoch=int.from_bytes(record[:8], "little"), assignment=record[200:264].hex(),
                freezePresent=freeze is not None, selected=selected is not None)
    if selected is None:
        return info
    gate.require(len(selected) == 256 + 4 * 132 and selected[128:192] == current,
                 "invalid_assignment")
    gate.require(freeze is not None and len(freeze) >= 489 and freeze[128:192] == current, "invalid_freeze")
    # CommonRoleFreeze::id hashes the signed terms and Borsh candidate vector independently.
    def digest(label, value):
        return sha3_512(b"MISAKA/TB1/common-role/" + label + b"/v1" + value).digest()
    count = int.from_bytes(freeze[485:489], "little")
    gate.require(4 <= count <= 4096 and len(freeze) == 489 + count * 132, "invalid_freeze_census")
    successor = digest(b"freeze", freeze[64:320] + digest(b"terms", freeze[321:485]) + digest(b"candidates", freeze[485:]))
    gate.require(successor == selected[192:256], "wrong_successor")
    def seats(prefix):
        return [i for i in range(4) if prefix + successor + bytes([i]) in rows]
    info.update(successor=successor.hex(), keys=seats(b"TB1/common-role/keys/v1/"),
                keyPoints=seats(b"TB1/common-role/key-point/v1/"), consents=seats(b"TB1SCN01"),
                commitments=[p.decode() for p in (b"TB1SCH06", b"TB1COA01", b"TB1CCP01",
                             b"TB1/stage-capacity/v1/") if p + successor in rows])
    return info


# The pinned wRPC adapter exposes the method and this exact JSON error as
# a RuntimeError. Do not retry generic errors, malformed replies or timeouts.
TB1_UNAVAILABLE = ("getPalwFenceSchedule: {'code': 0, 'message': "
                   "'TB1 selected ledger unavailable at requested tip', 'data': None}")


def collect(peers, *, exposure_sompi=None, model_ids=None, smol_binding=False):
    gate.require(not smol_binding or (model_ids and smol.CLASS in model_ids), "smol_binding_needs_smol_model")
    if model_ids is not None:
        gate.validate_model_ids(model_ids)
        gate.require(exposure_sompi is None or exposure_sompi == gate.SERVICE_BOND_SOMPI,
                     "model_reads_require_original_service_bond")
        exposure_sompi = gate.SERVICE_BOND_SOMPI
    exposures = ["1", "100000000"]
    if exposure_sompi is not None:
        gate.require(gate.uint(exposure_sompi) and exposure_sompi > 0, "invalid_candidate_exposure")
        if str(exposure_sompi) not in exposures:
            exposures.append(str(exposure_sompi))
    # This is a read-only observation. Never retarget a transaction, a
    # signing request, or an existing checkpoint. Recollect all four peers.
    for attempt in (1, 2):
        sample = _collect_once(peers, exposures, model_ids, smol_binding)
        if sample is not None:
            sample["candidateReadAttempts"] = attempt
            return sample
    raise RuntimeError(TB1_UNAVAILABLE)


def candidate_summary(candidates, block, exposure, roster):
    """Compare operator and bond together at the requested exposure only."""
    def identity(row):
        return (row["operator"], row["transactionId"], row["index"])

    gate.require(candidates["point"] == block and gate.uint(candidates["exposureSompi"])
                 and candidates["exposureSompi"] == int(exposure) and type(candidates["maxCandidates"]) is int
                 and candidates["maxCandidates"] == 4096 and type(candidates["commonRolesActive"]) is bool
                 and isinstance(candidates["seats"], list) and len(candidates["seats"]) <= 4096,
                 "candidate_probe_mismatch")
    ids = {identity(r) for r in candidates["seats"]}
    gate.require(len(ids) == len(candidates["seats"]), "duplicate_candidate")
    return dict(seats=len(ids), active=candidates["commonRolesActive"],
                matchingProvisionalSeats=[r["seat"] for r in roster["seats"] if identity(r) in ids],
                digest=sha256(json.dumps(candidates, sort_keys=True, separators=(",", ":")).encode()).hexdigest())


def admission_read(peer, key, *, binding=False):
    reply = peer.call("getPalwFenceSchedule", {"view": "mad2-admission", "key": key})
    gate.require(type(reply["available"]) is bool and type(reply["found"]) is bool, "invalid_admission_response")
    if not reply["available"] or not reply["found"]:
        gate.require(key and not reply["found"], "authority_view_unavailable")
        return {"status": "not_found" if reply["available"] else "unavailable"}
    data = json.loads(reply["viewJson"], object_pairs_hook=gate.unique_object)
    gate.require(gate.uint(reply["nowDaa"]) and reply["nowDaa"] == data["nowDaa"], "admission_clock_mismatch")
    row = {k: data[k] for k in ("kind", "selectedBlock", "selectedDaa", "nowDaa", "authorityEnrolled", "authority")}
    if key:
        model = data["model"]
        gate.require(isinstance(model, dict) and model.get("model") == key, "wrong_admission_model")
        keys = ("model", "effectiveAdmissionYes", "miningAuthorized")
        if binding:
            keys += ("registeredTirInventoryRoot", "activeContainerRegistrantBond", "containerBinding")
        row["model"] = {k: model[k] for k in keys if k in model}
    return row


def registrant_address(payload):
    """PubKeyHashMlDsa87 (2) on misakatest, crypto/addresses/src/bech32.rs."""
    # 65 bytes are exactly 104 five-bit words.
    value = int.from_bytes(b"\x02" + payload, "big")
    words = [(value >> shift) & 31 for shift in range(515, -1, -5)]
    checksum = 1
    for word in [ord(c) & 31 for c in "misakatest"] + [0] + words + [0]*8:
        top = checksum >> 35
        checksum = ((checksum & 0x07ffffffff) << 5) ^ word
        for i, mask in enumerate((0x98f2bc8e61, 0x79b76d99e2, 0xf33e5fb3c4, 0xae2eabe2a8, 0x1e4f43e470)):
            if top & (1 << i):
                checksum ^= mask
    words.extend(((checksum ^ 1) >> shift) & 31 for shift in range(35, -1, -5))
    return "misakatest:" + "".join("qpzry9x8gf2tvdw0s3jn54khce6mua7l"[w] for w in words)


def smol_binding_read(peer, model_read, cp, virtual):
    """Compare the selected SmolLM2 projection, named bond and two possible binding inputs."""
    model = model_read.get("model", {})
    inventory = model.get("registeredTirInventoryRoot")
    active = model.get("activeContainerRegistrantBond")
    bound = model.get("containerBinding")
    gate.require(inventory is None or gate.digest64(inventory), "invalid_binding_inventory")
    if active is not None:
        gate.require(isinstance(active, str) and ":" in active, "invalid_binding_bond")
        tx, idx = active.split(":", 1)
        gate.require(gate.digest64(tx) and idx.isdigit() and str(int(idx)) == idx
                     and int(idx) < 2**32, "invalid_binding_bond")
    status = "unbound" if "containerBinding" in model else "unobserved"
    if bound is not None:
        gate.require(isinstance(bound, dict) and gate.digest64(bound.get("containerRoot"))
                     and gate.uint(bound.get("boundDaa")) and bound["boundDaa"] <= cp["daa"],
                     "invalid_container_binding")
        status = "matching" if bound["containerRoot"] == smol.CONTAINER else "conflicting"

    # Only query the pinned registrant. A different or missing active bond
    # cannot borrow the pinned bond's public key.
    tx, idx = smol.REGISTRANT_BOND.split(":")
    facts = peer.call("getPalwProducerFacts", dict(classId=smol.CLASS, bondTransactionId=tx,
                                                   bondIndex=int(idx), withBond=True))
    coins = peer.call("getPalwAcceptanceReads", dict(reserveBlocks=[], outpoints=list(smol.ROOTS)))
    address = script = locks = None
    gate.require(type(facts.get("available")) is bool and type(coins.get("available")) is bool,
                 "invalid_binding_availability")
    if facts["available"]:
        gate.require(facts["chainPoint"] == cp["block"] and gate.uint(facts["daaScore"])
                     and facts["daaScore"] == virtual and facts["classId"] == smol.CLASS
                     and type(facts["bondKnown"]) is bool, "binding_producer_point_mismatch")
        locks = facts.get("lockedBondOutpoints")
        gate.require(locks is None or (isinstance(locks, list) and all(isinstance(k, str) for k in locks)),
                     "invalid_binding_locks")
        key = facts.get("bondRegisteredPubkey")
        if facts["bondKnown"] and key:
            gate.require(isinstance(key, str) and len(key) == 2 * 2592
                         and bytes.fromhex(key).hex() == key, "invalid_registrant_key")
            payload = blake2b(bytes.fromhex(key), key=b"kaspa-pq-v2/address/mldsa87").digest()
            address = registrant_address(payload)
            script = "000076c440" + payload.hex() + "88a6"
    fees = []
    if coins["available"]:
        gate.require(coins["sink"] == cp["block"] and gate.uint(coins["virtualDaa"])
                     and coins["virtualDaa"] == virtual and coins["reserveBalances"] == []
                     and [r["outpoint"] for r in coins["outpoints"]] == list(smol.ROOTS),
                     "binding_fee_point_or_order_mismatch")
        for row in coins["outpoints"]:
            point = row["outpoint"]
            gate.require(type(row["present"]) is bool and gate.uint(row["amount"])
                         and gate.uint(row["blockDaaScore"]) and type(row["isCoinbase"]) is bool
                         and gate.uint(row["scriptVersion"]) and row["scriptVersion"] < 65536
                         and isinstance(row["scriptHex"], str), "invalid_binding_fee")
            actual = format(row["scriptVersion"], "04x") + row["scriptHex"]
            fees.append(dict(row, expectedAmountSompi=smol.ROOTS[point],
                             amountMatches=row["present"] and row["amount"] == smol.ROOTS[point],
                             expectedScriptMatches=row["present"] and actual == smol.SCRIPT,
                             activeRegistrantScriptMatches=(actual == script if row["present"] and script
                                                            and active == smol.REGISTRANT_BOND else None),
                             priorToCommittedParent=row["present"] and row["blockDaaScore"] < cp["parentDaa"],
                             listedByPalwLocks=None if locks is None else point in locks))
    return dict(selectedBlock=cp["block"], selectedDaa=cp["daa"], virtualDaa=virtual,
                expectedInventory=smol.INVENTORY, expectedContainer=smol.CONTAINER, containerStatus=status,
                inventoryMatches=None if inventory is None else inventory == smol.INVENTORY,
                expectedRegistrantBond=smol.REGISTRANT_BOND, expectedRegistrantAddress=smol.ADDRESS,
                activeBondMatches=None if active is None else active == smol.REGISTRANT_BOND,
                producerFactsAvailable=facts["available"], namedBondAddress=address,
                namedBondKnown=facts["bondKnown"] if facts["available"] else None,
                namedBondListedByPalwLocks=None if locks is None else smol.REGISTRANT_BOND in locks,
                activeAddressMatches=address == smol.ADDRESS if address and active == smol.REGISTRANT_BOND else None,
                feeReadAvailable=coins["available"], feeCandidates=fees, feeInputSelected=False,
                spendabilityProven=False, signingAuthorized=False, enrollmentEligibilityProven=False)


def _collect_once(peers, exposures, model_ids=None, smol_binding=False):
    plan = pinned_document("testnet12-tb1-predecessor-public.json",
                           "324b91c4b6117adfd9e7310c2e30d5f4c1cb7d514e0bb174eb502167d7946380")
    roster = pinned_document("testnet12-tb1-successor-public/candidate-bindings.json",
                             "232d7121f9c9b378747583e8e104f632a63bb19a039f85c48e8bb1fa7e5ee841")
    block = peers[0].call("getBlockDagInfo")["sink"]
    scores = dict(include_selected_daa=True, include_parent_daa=True) if model_ids else {}
    with ThreadPoolExecutor(4) as pool:
        before = observe(peers, block, map_peers=pool.map, **scores)
    origin = gate.snapshot(before)

    def read(peer):
        rows = read_committed_court_rows(peer, before["checkpoint"])
        parent = committed_parent(rows)
        if model_ids:
            # The child commits the parent's PALW root. Its own DAA and Blue
            # cannot be substituted for the parent's scores.
            header = selected(peer, before["checkpoint"]["parent"])
            parent["selectedParent"] = {k: header[k] for k in ("block", "daa", "blue")}
            parent["mad2History"] = gate.history_counts(rows)
        tb1 = read_view(peer, "tb1-committee", plan["planBorshHex"])
        parent["committee"] = {k: tb1[k] for k in ("commonRolesActivationDaa", "network", "nowDaa",
                                "selectedTip", "selectedTipBlueScore", "initialRecovery")}
        mad = admission_read(peer, "") if model_ids else read_view(peer, "mad2-admission")
        view = dict(tb1={k: tb1[k] for k in ("nowDaa", "selectedTip", "initialRecovery", "bootstrapPreparation",
                                                 "timingInput", "commonRolesActivationDaa")},
                    mad2={k: mad[k] for k in ("kind", "selectedBlock", "selectedDaa", "nowDaa", "authorityEnrolled",
                                              "authority")})
        if model_ids:
            view["modelAdmissions"] = {key: admission_read(peer, key, binding=smol_binding and key == smol.CLASS)
                                       for key in model_ids}
        for exposure in exposures:
            try:
                key = f"{block}/{exposure}/4096"
                if model_ids:
                    reply = peer.call("getPalwFenceSchedule", {"view": "tb1-common-candidates", "key": key})
                    gate.require(reply["available"] is True and reply["found"] is True
                                 and reply["nowDaa"] == before["checkpoint"]["daa"], "candidate_clock_mismatch")
                    candidates = json.loads(reply["viewJson"], object_pairs_hook=gate.unique_object)
                else:
                    candidates = read_view(peer, "tb1-common-candidates", key)
            except RuntimeError as exc:
                if exc.args == (TB1_UNAVAILABLE,):
                    return None
                raise
            view[exposure] = candidate_summary(candidates, block, exposure, roster)
            if model_ids:
                view[exposure].update(point=candidates["point"], nowDaa=reply["nowDaa"],
                                      exposureSompi=candidates["exposureSompi"])
                if int(exposure) == gate.SERVICE_BOND_SOMPI:
                    from testnet12_mad2_funding import capture
                    view["mad2Funding"] = capture(peer, candidates, gate.OLD_CUT, details=smol_binding)
        if smol_binding:
            view["smolBinding"] = smol_binding_read(peer, view["modelAdmissions"][smol.CLASS],
                                                    before["checkpoint"], origin[2])
        return parent, view

    with ThreadPoolExecutor(4) as pool:
        facts = list(pool.map(read, peers))
        if None in facts:
            return None
        after = observe(peers, block, map_peers=pool.map, **scores)
    gate.require(origin[1:] == gate.snapshot(after)[1:] and before["checkpoint"] == after["checkpoint"],
                 "observation_changed")
    result = dict(diagnosticOnly=True, before=before, after=after, committedParent=[r[0] for r in facts],
                  views=[r[1] for r in facts])
    if len(exposures) == 3:
        result["additionalExposureSompi"] = int(exposures[2])
    gate.check_committee(result, before["checkpoint"], [])
    if model_ids:
        result["admissionCaptureVersion"] = 3
        result["modelIds"] = list(model_ids)
    reasons = []
    summary = gate.authority_summary(result, origin[1], origin[0], gate.ORIGINAL_SERVICE_END, reasons)
    if model_ids:
        result.update(authorityObservation=summary, reasons=reasons)
    return result


def collect_selected(peers):
    block = peers[0].call("getBlockDagInfo")["sink"]
    with ThreadPoolExecutor(4) as pool:
        samples = [observe(peers, block, map_peers=pool.map, include_selected_daa=True) for _ in range(2)]
    return dict(diagnosticOnly=True, before=samples[0], after=samples[1])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ports", type=int, nargs=4, required=True)
    parser.add_argument("--model-id", action="append", help="repeat for each model; probes the original service bond")
    parser.add_argument("--smol-binding", action="store_true", help="also compare SmolLM2 binding, registrant, fee candidates and service bond collateral")
    probes = parser.add_mutually_exclusive_group()
    probes.add_argument("--candidate-exposure-sompi", type=int,
                        help="additional read-only TB1 candidate probe at the requested exposure")
    probes.add_argument("--selected-only", action="store_true",
                        help="capture the selected checkpoint for the selected DAA +100 diagnostic")
    args = parser.parse_args()
    if args.model_id and args.selected_only:
        parser.error("--model-id cannot be combined with --selected-only")
    if args.smol_binding and smol.CLASS not in (args.model_id or []):
        parser.error("--smol-binding requires the pinned SmolLM2 --model-id")
    gate.require(len(set(args.ports)) == 4 and all(0 < p < 65536 for p in args.ports), "distinct_ports_required")
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc(port=port, timeout=120))) for port in args.ports]
        report = collect_selected(peers) if args.selected_only else collect(
            peers, exposure_sompi=args.candidate_exposure_sompi, model_ids=args.model_id, smol_binding=args.smol_binding)
        print(json.dumps(report, sort_keys=True, allow_nan=False))


if __name__ == "__main__":
    main()
