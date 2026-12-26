"""Offline Holder review. Use only the native inspect command on public documents."""
from hashlib import blake2b, sha256
from pathlib import Path, PurePosixPath
import subprocess
import tempfile

from smol_admission_carriers import point
from testnet12_mad2_first_preflight import network_domain
from testnet12_mad2_payments import canonical, document
from testnet12_tb1_holder_review import candidate, local, owner_for, PUBLIC, require, review, TUNNEL_BONDS, uint

tb = candidate.tb
DOCS = {"operation-policy": "autonomous-operation-policy-v1.json",
        "duty-keys": "resident-duty-key-policy-v1.json", "common-fees": "common-fees.json",
        "managed-archives": "managed-court-archives-v1.json"}
TOKEN = "resident-role-publication-v1.packet"


def role_scope(duty_id):
    require(any(tb.digest(duty_id, 64)), "empty duty authority")
    return dict(outpoint="ordinary-policy", packet=TOKEN, assignment=duty_id)


def check_archives(pairs, total, live, payload, *, relative=False):
    require(0 < tb.uint(live) <= min(128, tb.uint(total)) and total <= 4096
            and tb.uint(payload) and isinstance(pairs, list) and 1 <= len(pairs) <= 8, "invalid archive bounds")
    paths = []
    for pair in pairs:
        tb.fields(pair, "directory backup")
        for text in pair.values():
            path = PurePosixPath(text)
            require(path.parts and text == str(path) and ".." not in path.parts and not (relative and path.is_absolute())
                    and all(not (p.is_relative_to(path) or path.is_relative_to(p)) for p in paths),
                    "need distinct non-nested archive roots")
            paths.append(path)


def unsigned_settings(duty_id, fee_cap, pairs, total, live, payload):
    """Prepare a dedicated ordinary ROLE fee scope and finite archive limits, never sign them."""
    require(tb.uint(fee_cap) >= tb.CONTROL_FLOOR, "fee bound below the ordinary carrier floor")
    check_archives(pairs, total, live, payload, relative=True)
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
    require(tb.uint(info["version"]) == 1 and info["kind"] == kind and info["signaturesVerified"] is signed
            and info["nativeAdmissionConfirmed"] is info["runtimeConfigurationInstalled"] is False
            and any(tb.digest(info["authorityId"], 64))
            and canonical(info["terms"]) == canonical(source["terms"] if signed else source), "wrong inspected authority")
    if kind == "operation-policy":
        # The CLI inspects the terms and embedded proof. Runtime deserialization
        # additionally rejects unknown fields on the signed outer object.
        tb.fields(source, "terms verification_key_hex signature_hex")
    return info


def fee_sources(payer, fees, excluded):
    """Include explicitly named common-fee inputs in the same no-reuse check."""
    sources = [point(s) for s in payer["authorized_sources"]]
    require(sources and payer.get("service_income") is None, "ordinary public funding requires explicit payer inputs")
    named = []
    for entry in fees["entries"]:
        outpoint = entry["outpoint"]
        if outpoint in ("ordinary-policy", "service-income", "gc2-reservation"):
            continue
        tx, index = outpoint.split(":")
        tb.digest(tx, 64)
        # Native fee-plan validation parses a u32. Normalize for collisions
        # with a policy input even if a named index has leading zeros.
        named.append(f"{tx}:{tb.uint(int(index), 32)}")
    combined = sources + named
    require(len(combined) == len(set(combined)) and not excluded.intersection(combined),
            "invalid payer inputs or initial funding overlap")
    return sources, named


def reconcile(cli, snapshot, documents, identity, bond, trial, daa):
    """Check one seat's four authorities together. No assertion about live UTXOs or disk paths."""
    require(identity["genesis"] == tb.GENESIS and trial["status"] == "UNADOPTED_CANDIDATE"
            and trial["signingAuthorized"] is trial["submitted"] is False, "not an unsigned candidate")
    return _reconcile_terms(cli, snapshot, documents, identity, bond, trial, daa)


def check_payer_custody(roster, owners, bond, payer):
    """Exclude known off-site owner keys. This cannot establish local key possession."""
    tb.digest(payer, 64)
    bonds = [row["index"] for row in roster["seats"]]
    require(len(bonds) == len(TUNNEL_BONDS) == len(owners["candidates"])
            and all(uint(i) for i in bonds) and set(bonds) == set(TUNNEL_BONDS)
            and uint(bond) and bond in bonds, "incomplete custody roster")
    worker = owner_for(roster, owners, bond)["roleCustodian"]
    for index in bonds:
        principal = owner_for(roster, owners, index)
        address = principal["ownerAddressPayload"]
        tb.digest(address, 64)
        require(payer != address or principal["ownerCustodian"] == worker,
                "ordinary fee payer belongs to a remote bond custodian")


def check_role_commitment(trial, *, edge_rules=None):
    """Bind to the caller's release-validated rules. Never guess from the 316 span."""
    span = tb.uint(trial["serviceSpanDaa"])
    if edge_rules is None:
        terms, raw = candidate.role_terms(trial["validFromDaa"], span, trial["ruleId"])
    else:
        import testnet12_tb1_edge_fence as edge
        terms, raw = edge.role_terms(trial["validFromDaa"], edge_rules)
        require(span == 316 and terms["next_schedule"] == trial["ruleId"]
                and terms["max_candidates"] == edge.LIMIT, "different EDGE-316 mandate")
    require(sha256(raw).hexdigest() == trial["roleTermsSha256"]
            and trial["rolePolicy"] == tb.hash_bytes("MISAKA/TB1/common-role/terms/v1", raw).hex()
            and terms["exposure_sompi"] == trial["exposureSompi"]
            and tb.uint(trial["blueStride"]) == 0 and tb.uint(trial["daaStride"]) == span,
            "service span or exposure differs from the installed ROLE terms")


def _reconcile_terms(cli, snapshot, documents, identity, bond, trial, daa, *, edge_rules=None):
    """Shared checks after authenticating either the offline trial or the live G1 terms."""
    require(set(documents) == set(DOCS) and snapshot["configs"]["initial-role-terms.borsh"] == trial["roleTermsSha256"]
            and all(sha256(raw).hexdigest() == snapshot["configs"][DOCS[k]] for k, raw in documents.items()),
            "different installed documents")
    views = {k: inspect(cli, k, raw) for k, raw in documents.items()}
    duty, payer, fees, archive = (views[k]["terms"] for k in ("duty-keys", "operation-policy", "common-fees", "managed-archives"))
    _, roster, funding, owners = candidate.review.sources()
    require(tb.uint(bond, 32) in {s["index"] for s in roster["seats"]}, "not a reviewed bond")
    owner = owner_for(roster, owners, bond)
    material = document((PUBLIC/f"bond-{bond}.json").read_bytes())
    keys = document(documents["duty-keys"])
    owner_key = tb.digest(keys["owner_key_hex"], 2592)
    worker_key = tb.digest(keys["worker_key_hex"], 2592)
    payer_key = tb.digest(document(documents["operation-policy"])["verification_key_hex"], 2592)
    address_domain = b"kaspa-pq-v2/address/mldsa87"
    require(owner["ownerKeySha256"] == sha256(owner_key).hexdigest()
            and owner["ownerAddressPayload"] == blake2b(owner_key, key=address_domain).hexdigest()
            and material["signingKeyHex"] == keys["worker_key_hex"]
            and duty["owner"] == blake2b(owner_key).hexdigest() and duty["worker"] == blake2b(worker_key).hexdigest()
            and duty["channels"] == [row["commitment"] for row in material["channels"]], "different owner or worker")
    # The ordinary fee signer may be independent of both duty principals.
    require(payer["payer"] == payer["change_recipient"] == blake2b(payer_key, key=address_domain).hexdigest(),
            "different operation payer or change recipient")
    check_payer_custody(roster, owners, bond, payer["payer"])
    check_archives(archive["pairs"], archive["maximum_total_claims"], archive["maximum_live_claims"],
                   archive["maximum_payload_bytes_per_claim"])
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
        check_role_commitment(trial, edge_rules=edge_rules)
    else:
        require(edge_rules is None, "EDGE-316 requires an explicit service span")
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
            and [e for e in fees["entries"] if e["packet"] == TOKEN] == [role_scope(views["duty-keys"]["authorityId"])]
            and all(not e["packet"].startswith("v7-role-fee-") and e["packet"] != "isolated-role-split-v4.packet"
                    for e in fees["entries"]), "wrong payer mandate or admission window")
    excluded = {s["outpoint"] for s in funding["transactions"]} | {point(s) for s in roster["seats"]}
    from smol_admission_carriers import CONSENT_FEE_INPUT
    excluded.add(CONSENT_FEE_INPUT)
    sources, named = fee_sources(payer, fees, excluded)
    require(start <= trial["validFromDaa"] and end >= service_end,
            "payer and duty do not cover the proposed run")
    fee_cap = min(tb.uint(payer["maximum_fee_per_action_sompi"]), tb.uint(fees["maximum_fee_sompi"]))
    reserve_limit = tb.uint(payer["maximum_reserved_input_sompi"])
    # A selected successor uses the same fixed-width TB1KEY02 carrier as
    # the opening. A larger UTXO cannot repair an insufficient signed cap.
    key_fee = tb.uint(trial["initialFeeEstimate"]["feesSompi"]["perKeyBinding"])
    require(tb.CONTROL_FLOOR <= key_fee <= fee_cap and reserve_limit > key_fee,
            "ordinary fee or input limit cannot cover the KEY02 estimate with positive change")
    require(tb.uint(daa) < tb.uint(trial["deadlineExclusiveDaa"]), "initial recovery admission already closed")
    return dict(reviewedSuccessors=6, serviceSpanDaa=span, serviceUntilExclusive=service_end, evidenceUntilExclusive=evidence_end,
                admissionFrom=start, admissionUntilExclusive=end, bond=bond, authorizedSources=sources+named,
                dutyAuthorityId=views["duty-keys"]["authorityId"], feePlanId=views["common-fees"]["authorityId"],
                payerAuthorityId=views["operation-policy"]["authorityId"], payerPublicKeySha256=sha256(payer_key).hexdigest(),
                policySourceCount=len(sources), namedFeeInputCount=len(named), selectedSourcesVerified=False,
                maximumFeePerAction=fee_cap, maximumReservedInputSompi=reserve_limit,
                minimumCarrierFeeSompi=tb.CONTROL_FLOOR, keyBindingEstimateSompi=key_fee,
                recurringFeeQuoteSompi=None, archivePathsVerified=False,
                archiveLivePayloadBytes=archive["maximum_live_claims"]*archive["maximum_payload_bytes_per_claim"],
                signingAuthorized=False, paymentAuthorized=False, nativeAdmissionConfirmed=False, submitted=False)


def inventory_preflight(inventory, expected, identity, trial):
    """List all four custodians' missing files before reading any authority copies."""
    require(identity["genesis"] == tb.GENESIS and all(
        all(pin.get(k) == identity[k] for k in ("genesis", "params", "schedule"))
        and uint(pin.get("importEpoch")) for pin in expected), "different Holder profile")
    report = review(inventory, expected, terms_sha256=trial["roleTermsSha256"])
    return dict(report, authorityDocumentsChecked=False, profile=identity)


def _check_split(report, snapshots, receipts, bundle):
    """The worker and owner observations must be from authenticated custody channels.

    A matching first-start layout still needs a live relay and proof of possession.
    Never treat a local mode pin or a caller-supplied policy ID as authority.
    """
    import testnet12_tb1_split_preflight as split

    rows = {str(s["bond"]): s for s in report["seats"] if s["splitOwner"]}
    require(isinstance(bundle, dict) and rows and set(bundle) == set(rows), "wrong split duty roster")
    for key, seat in rows.items():
        record = bundle[key]
        require(isinstance(record, dict) and set(record) == {"ownerCustodian", "roleCustodian", "owner", "worker"}
                and all(record[n] == seat[n] for n in ("ownerCustodian", "roleCustodian")),
                "different split custodians")
        snapshot = snapshots[seat["bond"]]
        require(not seat["missing"] and snapshot["keys"][split.OWNER] == "missing",
                "incomplete split worker inventory")
        receipt, = (r for r in receipts if r["bond"] == seat["bond"])
        seat["splitReview"] = split.review(
            record["worker"], record["owner"], policy_id=receipt["dutyAuthorityId"],
            policy_sha256=snapshot["configs"][DOCS["duty-keys"]])
        seat["inventoryHolds"].remove("splitCustodyPairUnverified")
        seat["inventoryHolds"].append("splitRelayAndPossessionUnverified")


def fleet(cli, inventory, expected, copies, identity, trial, daa, *, clients=None, split_inventories=None):
    """Never reuse the payer of a different seat or treat a static review as admission."""
    return _fleet(reconcile, cli, inventory, expected, copies, identity, trial, daa,
                  clients=clients, split_inventories=split_inventories)


def _fleet(check_seat, cli, inventory, expected, copies, identity, trial, daa, *, clients, split_inventories):
    report = inventory_preflight(inventory, expected, identity, trial)
    rows = {s["bond"]: s["snapshot"] for s in inventory["seats"]}
    require(set(copies) == set(rows), "need one authority bundle per seat")
    inputs = set()
    receipts, groups = [], []
    for seat in report["seats"]:
        bond = seat["bond"]
        receipt = check_seat(cli, rows[bond], copies[bond], identity, bond, trial, daa)
        sources = receipt.pop("authorizedSources")
        require(inputs.isdisjoint(sources), "payer inputs reused across seats")
        inputs.update(sources)
        receipts.append(receipt)
        if clients is not None:
            payer = document(copies[bond]["operation-policy"])["terms"]["payer"]
            groups.append((payer, sources))
    if split_inventories is not None:
        _check_split(report, rows, receipts, split_inventories)
    if clients is not None:
        from testnet12_tb1_selected_funding import observe
        observed = observe(clients, expected, identity, groups, authorities=receipts, include_opening=True)
        cp = observed["point"]
        # --daa is the selected header clock. The Holder checks its mandate
        # at the virtual DAA, which can advance without a change of sink.
        require(cp["daa"] == tb.uint(daa) and observed["selectedSourcesVerified"] is True
                and observed.get("openingInputsVerified") is True
                and tb.uint(cp["virtualDaa"]) < trial["deadlineExclusiveDaa"]
                and all(r["admissionFrom"] <= cp["virtualDaa"] < r["admissionUntilExclusive"] for r in receipts),
                "selected or virtual DAA differs from the reviewed recovery window")
        report.update(selectedSourcesVerified=observed["selectedSourcesVerified"], selectedFunding=observed)
        for receipt in receipts:
            receipt["selectedSourcesVerified"] = True
    return dict(report, authorities=receipts, distinctSources=len(inputs), authorityDocumentsChecked=True)


def main(argv=None):
    import argparse
    import testnet12_tb1_rc3 as rc

    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("original", "profile", "release", "trial", "peers", "holders"):
        parser.add_argument("--"+name, type=Path, required=True)
    parser.add_argument("--inventory-only", action="store_true", help="list custody gaps without opening copies or running the CLI")
    parser.add_argument("--split-inventories", type=Path,
                        help="worker and owner metadata by split bond, requires native document review")
    parser.add_argument("--copies", type=Path)
    parser.add_argument("--cli", type=Path)
    parser.add_argument("--daa", type=int, required=True, help="selected admission DAA for this static review")
    parser.add_argument("--funding-ports", nargs=4, type=int, help="four local RPC tunnels in inventory order, check starting fee sources")
    args = parser.parse_args(argv)
    if args.funding_ports and (args.inventory_only or len(set(args.funding_ports)) != 4
                               or not all(0 < p < 65536 for p in args.funding_ports)):
        parser.error("funding review requires four distinct ports and full document review")
    raw = args.profile.read_bytes()
    identity, stage = rc.pins(args.original.read_bytes(), raw, args.release.read_bytes())
    trial = document(args.trial.read_bytes())
    require(tb.uint(trial["activation"]) > stage["activation_daa"], "requires independent Fence")
    indexed = document(raw)["palw_common_duty"].get("common_role_release_v2") is not None
    report = candidate.preflight(identity, trial, indexed=indexed)
    inventory = document(args.holders.read_bytes())
    peers = document(args.peers.read_bytes())["peers"]
    result = inventory_preflight(inventory, peers, identity, report)
    if args.split_inventories and (args.inventory_only or result["missingConfigCount"]):
        parser.error("split custody review requires complete worker documents and native verification")
    if not args.inventory_only and not result["missingConfigCount"]:
        if not args.copies or not args.cli:
            parser.error("full document review requires --copies and --cli")
        copies = {}
        for seat in result["seats"]:
            bond = seat["bond"]
            copies[bond] = {}
            for kind, name in DOCS.items():
                with (args.copies/f"bond-{bond}"/name).open("rb") as file:
                    copies[bond][kind] = file.read(local.CONFIGS[name]+1)
        from contextlib import ExitStack, closing
        from misaka_wrpc_json import WsRpc
        with ExitStack() as stack:
            clients = [stack.enter_context(closing(WsRpc(port=p, timeout=60))) for p in args.funding_ports] if args.funding_ports else None
            split = document(args.split_inventories.read_bytes()) if args.split_inventories else None
            if args.split_inventories:
                require(isinstance(split, dict), "missing split inventories")
            result = fleet(args.cli, inventory, peers, copies, identity, report, args.daa,
                           clients=clients, split_inventories=split)
    result["isolatedAlternatingClock"] = report["isolatedAlternatingClock"]
    result["unsignedGeneration"] = {k: report[k] for k in (
        "status", "adopted", "initialScheduleId", "ruleId", "blueAfterResult", "daaAfterStart", "maxShift",
        "blueStride", "daaStride", "serviceSpanDaa", "roleTermsSha256", "initialFeeEstimate", "initialFunding")}
    print(canonical(result).decode())
    if not args.inventory_only and result["inventoryHeldBonds"]:
        raise SystemExit(2)


if __name__ == "__main__":
    main()
