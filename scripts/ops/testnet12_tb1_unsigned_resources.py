"""Offline RC3 Holder resource worksheet. No CLI, keys, RPC, filesystem probes or installation.

Run without arguments for a blank "worksheet" and fixed public reference
costs. Pipe that worksheet alone to --worksheet to check proposed values.
Archive input is {pairs: [{directory, backup}], total, live, payload}.
Ordinary sources are [{transactionId, index}]. Leave unknown values null
or empty. Authority IDs are unverified proposals, never derived from a
trial assignment or the seat's public key commitment.
"""
import argparse
import json
import sys

from smol_admission_carriers import CONSENT_FEE_INPUT, point
from testnet12_mad2_first_preflight import document
from testnet12_mad2_payments import canonical
from testnet12_public_fence_preflight import digest64, require
import testnet12_tb1_holder_authority as authority
from testnet12_tb1_selected_funding import opening_inputs, offer_minimum

tb = authority.tb
candidate = authority.candidate


def _reference():
    # Only fixed packet lengths are used. The relative trial cannot supply
    # live deadlines, a suite, an assignment or a fee mandate.
    sizing = tb.capacity_review(dict(rounds=candidate.review.window_rounds(), validFromDaa=0,
                                     deadlineExclusiveDaa=16), short_freeze=True, authenticated_handover=True)
    estimate = sizing["initialCarrierPacking"]
    _, roster, funding, owners = candidate.review.sources()
    fees = {r["stage"]: r for r in funding["transactions"]}
    seats, jobs = [], []
    for binding in roster["seats"]:
        bond = binding["index"]
        owner = authority.owner_for(roster, owners, bond)
        fee = fees[f"bond-{bond}"]
        jobs.append(dict(bond=bond, feeOutpoint=fee["outpoint"], feeCapSompi=fee["feeCapSompi"]))
        seats.append(dict(seat=binding["seat"], bond=bond,
                          splitOwner=owner["ownerCustodian"] != owner["roleCustodian"],
                          openingFeeCapSompi=fee["feeCapSompi"]))
    opening = candidate.opening_fees(estimate, jobs)
    protected = set(opening_inputs()) | {point(s) for s in roster["seats"]} | {CONSENT_FEE_INPUT}
    amounts = estimate["feesSompi"]
    return dict(seats=seats, opening=opening, openingEstimatesSompi=amounts,
                ordinaryControlFloorSompi=tb.CONTROL_FLOOR,
                ordinaryKeyEstimateSompi=amounts["perKeyBinding"],
                minimumInputForKeyWithChangeSompi=amounts["perKeyBinding"]+1,
                conservativeKeyOfferSompi=offer_minimum(amounts["perKeyBinding"]),
                miningPublicationScenarios=sizing["miningPublicationFees"],
                # These are logical ROLE costs, never Court payload limits.
                exchangeBytesPerSeatPerRound=sizing["privateCustody"]["logicalBytesPerSeatPerRound"],
                releasedBytesPerSeatWithColdCache=sizing["releasedCustody"]["logicalBytesPerSeatWithColdCache"],
                custodyScope=sizing["releasedCustody"]["scope"]), protected


def _blank(seats):
    return dict(genesis=tb.GENESIS, seats=[
        dict(seat=s["seat"], bond=s["bond"], archive=None, dutyAuthorityId=None,
             feeCapSompi=None, authorizedSources=[]) for s in seats])


def _draft(row, reference, protected, duties):
    tb.fields(row, "seat bond archive dutyAuthorityId feeCapSompi authorizedSources")
    archive, cap, duty = row["archive"], row["feeCapSompi"], row["dutyAuthorityId"]
    drafts = {}
    live_bytes = None
    if cap is not None:
        require(tb.uint(cap) >= reference["ordinaryKeyEstimateSompi"], "fee cap below KEY02 estimate")
    if duty is not None:
        require(digest64(duty) and duty not in duties, "invalid or repeated duty authority")
        duties.add(duty)
    if archive is not None:
        tb.fields(archive, "pairs total live payload")
        if cap is not None and duty is not None:
            drafts = authority.unsigned_settings(duty, cap, **archive)
        else:
            # No placeholder duty ID is ever supplied to the fee builder.
            authority.check_archives(**archive, relative=True)
            drafts["managed-archives"] = dict(version=1, genesis=tb.GENESIS, pairs=archive["pairs"],
                                             maximum_total_claims=archive["total"], maximum_live_claims=archive["live"],
                                             maximum_payload_bytes_per_claim=archive["payload"])
        require(all(chr(0) not in p for pair in archive["pairs"] for p in pair.values()), "invalid archive path")
        live_bytes = tb.uint(archive["live"]*archive["payload"])
    elif cap is not None and duty is not None:
        drafts["common-fees"] = dict(genesis=tb.GENESIS, maximum_fee_sompi=cap, entries=[authority.role_scope(duty)])
    sources = row["authorizedSources"]
    require(isinstance(sources, list) and len(sources) <= 131072, "invalid ordinary input count")
    if sources:
        for src in sources:
            tb.fields(src, "transactionId index")
            require(digest64(src["transactionId"]), "invalid transaction id")
        refs, _ = authority.fee_sources(dict(authorized_sources=sources), drafts.get("common-fees", dict(entries=[])), protected)
        protected.update(refs)
    files = {}
    for kind, value in drafts.items():
        name = authority.DOCS[kind]
        require(len(canonical(value)) <= authority.local.CONFIGS[name], "oversized draft")
        files[name] = value
    missing = [k for k in ("archive", "feeCapSompi", "dutyAuthorityId", "authorizedSources") if not row[k]]
    return dict(seat=row["seat"], bond=row["bond"], missingProposalFields=missing, unsignedDocuments=files,
                proposedSourceCount=len(sources), archiveLivePayloadBytes=live_bytes)


def prepare(worksheet=None):
    reference, protected = _reference()
    blank = _blank(reference["seats"])
    if worksheet is None:
        worksheet = blank
    tb.fields(worksheet, "genesis seats")
    require(worksheet["genesis"] == tb.GENESIS and isinstance(worksheet["seats"], list)
            and len(worksheet["seats"]) == 4, "wrong genesis or seat count")
    roster = {s["seat"]: s["bond"] for s in reference["seats"]}
    drafts, duties = [], set()
    for row in worksheet["seats"]:
        require(roster.pop(tb.uint(row["seat"]), None) == tb.uint(row["bond"]), "wrong or repeated seat")
        drafts.append(_draft(row, reference, protected, duties))
    return dict(reference=reference, worksheet=blank, proposals=sorted(drafts, key=lambda r: r["seat"]),
                diagnosticOnly=True, signingAuthorized=False, paymentAuthorized=False, submitted=False,
                authorityDocumentsChecked=False, selectedSourcesVerified=False, archivePathsVerified=False,
                nativeAdmissionConfirmed=False, runtimeConfigurationInstalled=False, recurringFeeQuoteSompi=None,
                unresolved=["Adopted ROLE terms, duty and payer mandates and split custody",
                            "Selected UTXOs, actual quotes, positive change, locks and existing reservations",
                            "Archive roots, independent backup, live inventory, free bytes, recovery and GC"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--worksheet", action="store_true", help="read public worksheet JSON from stdin")
    args = parser.parse_args()
    try:
        report = prepare(document(sys.stdin.buffer.read()) if args.worksheet else None)
    except (OSError, KeyError, ValueError, TypeError, IndexError):
        parser.error("invalid resource proposal or reference evidence")
    print(json.dumps(report, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
