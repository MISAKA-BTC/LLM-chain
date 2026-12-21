"""Offline diagnostics for Testnet12 RC3 across the *legacy* epoch-21 roll.

Only report what the saved selected views can rule out. No grant, profile,
authorization, signing, network access or changes to the supplied records.
"""
import argparse
from hashlib import sha256
import json
from pathlib import Path

from smol_admission_carriers import CLASS, REGISTRANT_BOND
from testnet12_first_lead import audit_legacy_roll, pending_census
from testnet12_mad2_first_preflight import document
from testnet12_mad2_handoff import same
from testnet12_mad2_models import REFERENCE
from testnet12_mad2_producer import FIRST_FROM, SPAN, UNIT, epoch, share, weight
from testnet12_public_fence_preflight import IDENTITY, require, uint


# Original public MAD2 profile as seen by the four peers at DAA 33,278.
RC3 = dict(genesis=IDENTITY["genesis"],
           params="16c4e75434e577f7668aea6c1a14b3e974b1c02d523a34d5728c12c2567afa5c",
           schedule="dc53cf7b750edc2a8a871fd59fdc00bfd572d06a567f5b3a72e6e9ef1d264bcd")
RECEIPT = REFERENCE.parent.parent / "testnet12-fence-30835-rc1/smol-assignment-tb1-744.json"
RECEIPT_SHA256 = "b3c447b8257502c40db58fba1d46f1bb5cbd671c203cfb26de4684718f753b01"


def _check_view(snapshot):
    a, cp, budget = snapshot["allocation"], snapshot["point"], snapshot["budget"]
    require(a["kind"] == "palwCapitalAssignment" and same(a["version"], 1)
            and a["bond"] == REGISTRANT_BOND and same(a["fence"], budget["fence"])
            and same(a["nowDaa"], cp["nowDaa"]) and same(a["pendingSinceEpoch"], 19),
            "different assignment owner, clock or origin")
    require(all(r["epoch"] == epoch(cp["daa"]) for r in budget["models"]),
            "stale model allocation row")
    require(all(uint(m["nowDaa"]) and m["nowDaa"] == cp["nowDaa"] and m["commonAdmissionActive"] is True
                for m in snapshot["models"].values()), "changed model clock or policy")
    require({r["model"] for r in snapshot["opening"]} ==
            {k for k, m in snapshot["models"].items() if m["marketExists"] and m["effectiveAdmissionYes"] is True},
            "changed admission coverage")
    for part in a["pending"] or a["effective"]:
        m = snapshot["models"][part["model"]]
        require(m["authorized"] is True and m["stopped"] is m["burnPaused"] is False
                and m["marketMigrationPending"] is False and m["marketMigrationWaitingClaim"] is None,
                "inconsistent authority or market")


def _epoch21(snapshot, evidence):
    cp, b = snapshot["point"], snapshot["budget"]
    model = evidence["model"]
    row = next(r for r in b["models"] if r["model"] == model)
    value, total = weight(row["weight"]), weight(b["epoch"]["sumA"])
    # Old policy: no dedicated unit. Gross capacity is monotone in DAA and
    # independent of the number of subsidy carves or remaining reservations.
    opened = b["epoch"]["startDaa"]
    ceiling = share((FIRST_FROM + SPAN - opened) * UNIT, value, total)
    candidate_deficit = None
    if not b["allocationRollPending"]:
        accrued = (cp["nowDaa"] - opened + 1) * UNIT
        candidate_deficit = share(accrued, value, total) - row["availableBlockUnits"]
    flags = []
    if ceiling >= UNIT:
        flags.append("fullLeadNotExcludedByCap")
    if evidence["reservedSompi"]:
        flags.append("rewardReserved")
    if evidence["blockUnitDeficit"] or candidate_deficit:
        flags.append("blockRoomBelowGross")
    if snapshot["models"][model]["selectedEpochAllocation"]["availableBlockUnits"] == 0:
        flags.append("saturatedSelectedRoom")
    return dict(**evidence, selectedWeight=row["weight"], selectedWeightSum=b["epoch"]["sumA"],
                grossEpochBlockUnits=ceiling, belowOneFullLead=ceiling < UNIT,
                candidateBlockUnitDeficit=candidate_deficit, flags=flags)


def exec_history(report, model):
    """Summarize a validated native interval only. A historical write can
    refute non-use even when the reservation no longer exists at either tip.
    """
    budget = report.get("execBudget")
    if budget is None:
        return dict(status="missingJournal", target=None, unattributed=None)
    owners = {row["model"]: row["counts"] for row in budget["owners"]}
    target, unknown = owners.get(model), owners.get(None)
    if target:
        status = "targetWriteObserved"
    elif unknown:
        status = "unattributedWrites"
    else:
        status = "noTargetWriteInInterval"
    return dict(status=status, checkedBlocks=budget["checkedBlocks"], writes=budget["writes"],
                target=target, unattributed=unknown)


def audit_history(before, after=None):
    """Compare saved four-peer observations. The old receipt is context, not ancestry."""
    roster = sorted(row["classId"] for row in document(REFERENCE.read_bytes())["classes"])
    if after is None:
        pending_census(before, roster, RC3)
        roll = None
    else:
        roll = audit_legacy_roll(before, after, roster, RC3)
        _check_view(after[0][1])
    old = before[0][1]
    _check_view(old)
    raw = RECEIPT.read_bytes()
    require(sha256(raw).hexdigest() == RECEIPT_SHA256, "changed archived assignment receipt")
    receipt = document(raw)["assignment"]
    total = weight(old["budget"]["epoch"]["sumA"])
    openings = {r["model"]: r for r in old["opening"]}
    rows = []
    for part in old["allocation"]["pending"]:
        model = part["model"]
        opening = openings[model]
        gaps = ["selectedAncestryFromRegistration", "artifactToBudgetModelHistory",
                "acceptedAndReleasedReservationsAllBonds", "firstUseAndExpiryHistory"]
        if opening["daa"] < FIRST_FROM - SPAN:
            gaps.append("preEpoch20AcceptanceHistory")
        if not total:
            gaps.append("epoch20Bootstrap")
        if roll is None:
            gaps.append("legacyEpoch21Roll")
        # Even a selected DAA of 34,239 may have more same-DAA children.
        gaps.append("remainingTransitionsThroughNextBoundary")
        item = dict(model=model, openingDaa=opening["daa"], openingBlock=opening["block"],
                    epoch20WeightSum=str(total), epoch20GrossBlockUnits=0 if total else None,
                    missingEvidence=gaps)
        if model == CLASS:
            require(receipt["amountSompi"] == part["amountSompi"] and receipt["promotionDaa"] == FIRST_FROM
                    and opening["daa"] <= receipt["acceptingDaa"], "archived assignment differs")
            item["archivedAssignment"] = dict(acceptingDaa=receipt["acceptingDaa"],
                                              allocationMode=receipt["allocationMode"],
                                              selectedAncestryConfirmed=False)
            if receipt["allocationMode"] == "bootstrap":
                gaps.append("epoch19BootstrapAcceptanceHistory")
        rows.append(item)
    if roll is not None:
        roll["evidence"] = [_epoch21(after[0][1], entry) for entry in roll["evidence"]]
    return dict(beforeBlock=old["point"]["block"], beforeDaa=old["point"]["daa"], models=rows,
                legacyRoll=roll, selectedAncestryConfirmed=False, lifetimeNonUseConfirmed=False,
                migrationAuthorized=False, signingAuthorized=False, deploymentAuthorized=False)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path, help="saved RC3 epoch-20 census")
    parser.add_argument("after", type=Path, nargs="?", help="saved RC3 epoch-21 census")
    args = parser.parse_args()
    try:
        before = document(args.before.read_bytes())["observations"]
        after = document(args.after.read_bytes())["observations"] if args.after else None
        require(isinstance(before, list) and (args.after is None or isinstance(after, list)),
                "expected observations arrays")
        print(json.dumps(audit_history(before, after), indent=2, allow_nan=False))
    except (OSError, ValueError, KeyError, TypeError, IndexError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
