"""Offline Holder review. Use only the native inspect command on public documents."""
from hashlib import blake2b, sha256
from pathlib import Path, PurePosixPath
import subprocess
import tempfile

from smol_admission_carriers import point
from testnet12_mad2_first_preflight import network_domain
from testnet12_mad2_payments import canonical, document
from testnet12_tb1_holder_review import candidate, local, PUBLIC, require

tb = candidate.tb
DOCS = {"operation-policy": "autonomous-operation-policy-v1.json",
        "duty-keys": "resident-duty-key-policy-v1.json", "common-fees": "common-fees.json",
        "managed-archives": "managed-court-archives-v1.json"}
TOKEN = "resident-role-publication-v1.packet"


def role_scope(duty_id):
    require(any(tb.digest(duty_id, 64)), "empty duty authority")
    return dict(outpoint="ordinary-policy", packet=TOKEN, assignment=duty_id)


def unsigned_settings(duty_id, fee_cap, pairs, total, live, payload):
    """Prepare a dedicated ordinary ROLE fee scope and finite archive limits, never sign them."""
    require(tb.uint(fee_cap) and 0 < tb.uint(live) <= min(128, tb.uint(total)) and total <= 4096
            and tb.uint(payload) and 1 <= len(pairs) <= 8, "invalid archive or fee bounds")
    paths = []
    for pair in pairs:
        tb.fields(pair, "directory backup")
        for text in pair.values():
            path = PurePosixPath(text)
            require(path.parts and text == str(path) and ".." not in path.parts and not path.is_absolute()
                    and all(not (p.is_relative_to(path) or path.is_relative_to(p)) for p in paths),
                    "need distinct non-nested relative archive roots")
            paths.append(path)
    return {"common-fees": dict(genesis=tb.GENESIS, maximum_fee_sompi=fee_cap, entries=[role_scope(duty_id)]),
            "managed-archives": dict(version=1, genesis=tb.GENESIS, maximum_total_claims=total,
                                     maximum_live_claims=live, maximum_payload_bytes_per_claim=payload, pairs=pairs)}


def inspect(cli, kind, raw):
    """Inspect a private, bounded snapshot, not a mutable path supplied by a custodian."""
    require(0 < len(raw) <= local.CONFIGS[DOCS[kind]], "invalid document size")
    source = document(raw)
    with tempfile.TemporaryDirectory() as root:
        path = Path(root) / DOCS[kind]
        path.write_bytes(raw)
        result = subprocess.check_output([cli, "palw", "resident-authority", "inspect", "--kind", kind,
                                          "--input", path, "--json"], timeout=30)
        info = document(result)
    signed = kind in ("operation-policy", "duty-keys")
    require(info["version"] == 1 and info["kind"] == kind and info["signaturesVerified"] is signed
            and info["nativeAdmissionConfirmed"] is info["runtimeConfigurationInstalled"] is False
            and any(tb.digest(info["authorityId"], 64))
            and canonical(info["terms"]) == canonical(source["terms"] if signed else source), "wrong inspected authority")
    return info


def reconcile(cli, snapshot, documents, identity, bond, trial, daa):
    """Check one seat's four authorities together. No assertion about live UTXOs or disk paths."""
    require(identity["genesis"] == tb.GENESIS and trial["status"] == "UNADOPTED_CANDIDATE"
            and trial["signingAuthorized"] is trial["submitted"] is False, "not an unsigned candidate")
    require(set(documents) == set(DOCS) and snapshot["configs"]["initial-role-terms.borsh"] == trial["roleTermsSha256"]
            and all(sha256(raw).hexdigest() == snapshot["configs"][DOCS[k]] for k, raw in documents.items()),
            "different installed documents")
    views = {k: inspect(cli, k, raw) for k, raw in documents.items()}
    duty, payer, fees, archive = (views[k]["terms"] for k in ("duty-keys", "operation-policy", "common-fees", "managed-archives"))
    _, roster, funding, owners = candidate.review.sources()
    require(tb.uint(bond, 32) in {s["index"] for s in roster["seats"]}, "not a reviewed bond")
    owner = next(s for s in owners["candidates"] if s["bondIndex"] == bond)
    material = document((PUBLIC/f"bond-{bond}.json").read_bytes())
    keys = document(documents["duty-keys"])
    payload = blake2b(tb.digest(keys["owner_key_hex"], 2592), key=b"kaspa-pq-v2/address/mldsa87").hexdigest()
    require(owner["ownerAddressPayload"] == payload and material["signingKeyHex"] == keys["worker_key_hex"]
            and duty["channels"] == [row["commitment"] for row in material["channels"]], "different owner or worker")
    require(all(t["genesis"] == tb.GENESIS for t in (duty, payer, fees, archive))
            and all((t["consensus_params"], t["consensus_schedule"]) == (identity["params"], identity["schedule"])
                    for t in (duty, payer)) and duty["version"] == 3 and duty["profile"] == tb.ADOPTED_STAGE_POLICY_ID
            and payer["network"] == network_domain(tb.GENESIS) and payer["gc2_profile"] is payer["fast_final_profile"] is None
            and duty["initial_assignment"] == trial["dutyAssignment"] and duty["initial_authority"] == trial["keyBoundAssignment"],
            "different public lineage")
    # Six handovers include preparing the seventh assignment. Its full
    # liability must fit even when the observation ends after generation six.
    # This admission floor does not extend or reset a finite authority.
    span = trial.get("serviceSpanDaa", 368)
    service_end, evidence_end = candidate.service_horizon(trial["validFromDaa"], 7, span)
    if "serviceSpanDaa" in trial:
        terms, raw = candidate.role_terms(trial["validFromDaa"], span, trial["ruleId"])
        require(sha256(raw).hexdigest() == trial["roleTermsSha256"]
                and terms["exposure_sompi"] == trial["exposureSompi"]
                and tb.uint(trial["blueStride"]) == 0 and tb.uint(trial["daaStride"]) == span,
                "service span or exposure differs from the installed ROLE terms")
    require((trial.get("generationSevenServiceEnd"), trial.get("generationSevenEvidenceEnd"))
            == (service_end, evidence_end), "missing or inconsistent seventh generation horizon")
    require(duty["maximum_successor_generations"] >= 6 and duty["maximum_bindings"] >= 6
            and duty["maximum_role_exposure_sompi"] >= trial["exposureSompi"]
            and duty["maximum_service_until_daa"] >= service_end
            and duty["maximum_evidence_until_daa"] >= evidence_end,
            "duty mandate does not cover seventh generation preparation")
    start = max(duty["not_before_daa"], payer["not_before_daa"])
    end = min(duty["expires_daa"], payer["expires_daa"])
    require(start <= tb.uint(daa) < end and payer["fee_plan"] == views["common-fees"]["authorityId"]
            and role_scope(views["duty-keys"]["authorityId"]) in fees["entries"]
            and all(not e["packet"].startswith("v7-role-fee-") for e in fees["entries"]), "wrong payer mandate or admission window")
    excluded = {s["outpoint"] for s in funding["transactions"]} | {point(s) for s in roster["seats"]}
    from smol_admission_carriers import CONSENT_FEE_INPUT
    excluded.add(CONSENT_FEE_INPUT)
    sources = [point(s) for s in payer["authorized_sources"]]
    require(sources and len(sources) == len(set(sources)) and not excluded.intersection(sources),
            "invalid payer inputs or initial funding overlap")
    require(start <= trial["validFromDaa"] and end >= service_end,
            "payer and duty do not cover the proposed run")
    fee_cap = min(tb.uint(payer["maximum_fee_per_action_sompi"]), tb.uint(fees["maximum_fee_sompi"]))
    require(fee_cap > 0, "empty operation fee cap")
    return dict(reviewedSuccessors=6, serviceSpanDaa=span, serviceUntilExclusive=service_end, evidenceUntilExclusive=evidence_end,
                admissionFrom=start, admissionUntilExclusive=end, bond=bond, authorizedSources=sources,
                maximumFeePerAction=fee_cap, recurringFeeQuoteSompi=None,
                archiveLivePayloadBytes=archive["maximum_live_claims"]*archive["maximum_payload_bytes_per_claim"],
                signingAuthorized=False, paymentAuthorized=False, nativeAdmissionConfirmed=False, submitted=False)


def fleet(cli, inventory, expected, copies, identity, trial, daa):
    """Never reuse the payer of a different seat or treat a static review as admission."""
    from testnet12_tb1_holder_review import review

    report = review(inventory, expected, terms_sha256=trial["roleTermsSha256"])
    rows = {s["bond"]: s["snapshot"] for s in inventory["seats"]}
    require(set(copies) == set(rows), "need one authority bundle per seat")
    inputs = set()
    receipts = []
    for seat in report["seats"]:
        bond = seat["bond"]
        receipt = reconcile(cli, rows[bond], copies[bond], identity, bond, trial, daa)
        sources = receipt.pop("authorizedSources")
        require(inputs.isdisjoint(sources), "payer inputs reused across seats")
        inputs.update(sources)
        receipts.append(receipt)
    return dict(report, authorities=receipts, distinctSources=len(inputs), runtimeConfigurationInstalled=False)


def main():
    import argparse
    import testnet12_tb1_rc3 as rc

    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("original", "profile", "release", "trial", "peers", "holders", "copies", "cli"):
        parser.add_argument("--"+name, type=Path, required=True)
    parser.add_argument("--daa", type=int, required=True, help="selected admission DAA for this static review")
    args = parser.parse_args()
    raw = args.profile.read_bytes()
    identity, stage = rc.pins(args.original.read_bytes(), raw, args.release.read_bytes())
    trial = document(args.trial.read_bytes())
    require(tb.uint(trial["activation"]) > stage["activation_daa"], "requires independent Fence")
    indexed = document(raw)["palw_common_duty"].get("common_role_release_v2") is not None
    report = candidate.preflight(identity, trial, indexed=indexed)
    inventory = document(args.holders.read_bytes())
    peers = document(args.peers.read_bytes())["peers"]
    copies = {}
    from testnet12_tb1_holder_review import TUNNEL_BONDS
    for bond in TUNNEL_BONDS:
        copies[bond] = {}
        for kind, name in DOCS.items():
            with (args.copies/f"bond-{bond}"/name).open("rb") as file:
                copies[bond][kind] = file.read(local.CONFIGS[name]+1)
    review = fleet(args.cli, inventory, peers, copies, identity, report, args.daa)
    review["isolatedAlternatingClock"] = report["isolatedAlternatingClock"]
    review["unsignedGeneration"] = {k: report[k] for k in (
        "status", "adopted", "initialScheduleId", "ruleId", "blueAfterResult", "daaAfterStart", "maxShift",
        "blueStride", "daaStride", "serviceSpanDaa", "roleTermsSha256", "initialFeeEstimate", "initialFunding")}
    print(canonical(review).decode())


if __name__ == "__main__":
    main()
