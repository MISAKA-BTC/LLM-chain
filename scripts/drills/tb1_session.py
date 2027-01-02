"""Extend the 46-case ledger for RFC-0006 succession. No node or public operations.

Use init PATH --session NAME --commit FULL40 --binary-sha256 HEX64, then
check PATH --ready, --close or --complete. Keep the full commit in profile.
Each PASS row names a JSON receipt in its evidence list, alongside the raw
artifacts. Its sources are those same {path,sha256} pairs excluding the receipt.
C05 and D05 use their timing file as receipt. Additional group receipts have
checks mapping each scenario to {outcome,source}, with source a raw path.
See tests/test_tb1_session.py for the measured fields. Evidence review remains
necessary even when all machine checks pass.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import sys

import devnet_verification as matrix
import devnet_suites as suites
from devnet_verification import require, text, unique
from devnet_network_parity import compare, digest
from devnet_tb1_handover import identity

# Keep the original 46 IDs and criteria intact. Associate each added group
# with the original obligations that its traces have to document.
GROUPS = {
    "intent": ("A08 A10 A11", {
        "accepted": "beforeCut stableRoster",
        "rejected": "atCut afterCut withdrawn wrongKey duplicateOperator duplicateLaneBond sharedPaymentInput",
    }),
    "promotion": ("A09 A10 A11", {
        "seated": "vacant0 vacant1 vacantMultiple vacant4 reverseArrival",
        "rejected": "latePrimary skipReserve afterFour redraw",
        "held": "exhausted missingHistory",
    }),
    "handover": ("A08 A09 A12", {
        "startedOnce": "predecessorsOffline ordinary replay sameSuccessor",
        "restored": "alreadyStarted",
        "rejected": "twoVotes duplicateVote differentBody missingRegistration",
    }),
    "recovery": ("A09 A12 B06 B07", {
        "final": "planAbsent registrationShort expired",
        "rejected": "stillAuthorized sharedRelease changedPopulation",
    }),
    "halt": ("A12 B07", {
        "held": "disconnect missingOrder expiredOrder insufficientQuorum noResources unstable conflicting",
        "rejected": "directExec directPanel extendTerm recursiveRecovery",
        "preserved": "priorObligations independentWork",
    }),
    "restore": ("A13 B07 D11", {
        "matched": "competingStart alternateBranch preSign postSign preConsume postConsume "
                   "restart reorg prunedIBD archivalIBD legacyDeadlines legacySingleUse",
        "measured": "stoppedPalwTransport selectiveWithdrawal concentration commonFailure inclusionDelay",
    }),
}


def extras():
    return [dict(id=name, cases=cases.split(), expected={key: outcome for outcome, keys in outcomes.items()
                                                        for key in keys.split()},
                 plan="", status="NOT_RUN", result="", next="", evidence=[])
            for name, (cases, outcomes) in GROUPS.items()]


def create(session, commit, binary, *, w15=False):
    require(digest(commit, 40) and digest(binary), "invalid fixed candidate")
    data = dict(matrix.create(session, w15=w15), commit=commit, binarySha256=binary, tb1=extras(),
                suites=suites.plan(GROUPS, w15=w15))
    if w15:
        data["paidModelProfile"] = "W15"
    return data


def paid_final(item):
    require(identity(item["job"]) and identity(item["claim"]) and identity(item["finalBlock"])
            and item["g14Claim"] == item["finalClaim"] == item["claim"]
            and item["inference"] is True and item["fullReplay"] is True
            and item["paid"] is True, "missing same-claim paid G14 Final")


def outpoint(value):
    return (type(value) is dict and identity(value["transactionId"])
            and type(value["index"]) is int and 0 <= value["index"] < 2**32)


def measured(case, receipt, *, legacy=False, w15=False, expected_models=None):
    if case == "A09":
        previous, seen = None, set()
        chain = receipt["generations"]
        require(type(chain) is list and len(chain) >= 7, "six consecutive handovers required")
        for generation, row in enumerate(chain, 1):
            current = row["assignment"]
            require(type(row["generation"]) is int and row["generation"] == generation
                    and row["predecessor"] == previous and identity(current) and current not in seen
                    and row["accepted"] is True and type(row["registrations"]) is int and row["registrations"] == 4,
                    "discontinuous committee generation")
            previous = current
            seen.add(current)
        require(chain[6]["nextPrepared"] is True, "seventh generation not prepared")
    elif case == "B01":
        models = receipt["paidModels"]
        count = 5 if w15 else 6
        require(type(models) is list and len(models) == count, "incomplete paid model set")
        if w15:
            from paid_model_admission_fleet import BASE
            require(isinstance(expected_models, list) and len(expected_models) == count
                    and BASE not in expected_models and sorted(item["model"] for item in models) == expected_models,
                    "B01 differs from the W15 launch catalog")
        for item in models:
            paid_final(item)
            require(identity(item["model"]), "missing model ID")
        for field in ("model", "claim", "job"):
            require(len({item[field] for item in models}) == count, "reused paid " + field)
    elif case == "B06":
        paid_final(receipt)
        require(type(receipt["activeBftSeats"]) is int and receipt["activeBftSeats"] == 0
                and receipt["previouslyAuthorized"] is True and receipt["votingDisabled"] is True,
                "BFT outage not observed")
    elif case == "C01":
        paid_final(receipt)
        require(identity(receipt["awardBlock"]) and receipt["naturalAward"] is True, "missing natural award")
    elif case == "C03":
        require(identity(receipt["awardBlock"]) and receipt["mature"] is True
                and outpoint(receipt["settledOutput"]), "missing mature settlement")
    elif case == "C05":
        require(identity(receipt["job"]) and identity(receipt["nextJob"])
                and receipt["job"] != receipt["nextJob"]
                and outpoint(receipt["settledOutput"]) and outpoint(receipt["reinvestedInput"])
                and receipt["reinvestedInput"] == receipt["settledOutput"]
                and receipt["nextJobAccepted"] is True, "missing reinvestment or unattended follow-up")
    elif case == "D05":
        require(type(receipt["cycles"]) is int and receipt["cycles"] >= (5040 if legacy else matrix.MARKET_CYCLES), "missing consensus cycles")


def check_group(row, receipt, sources):
    checks = receipt["checks"]
    require(type(checks) is dict and set(checks) == set(row["expected"]), "incomplete TB1 scenarios")
    for key, expected in row["expected"].items():
        sample = checks[key]
        require(sample["outcome"] == expected and sample["source"] in sources, f"{row['id']}/{key} evidence mismatch")
        if expected in ("startedOnce", "final", "held"):
            require(type(sample["starts"]) is int and sample["starts"] == (0 if expected == "held" else 1),
                    "unexpected start count")
        if expected == "startedOnce":
            voters = sample["voters"]
            require(type(voters) is list and all(type(v) is int and 0 <= v < 4 for v in voters)
                    and len(voters) == len(set(voters)) == 3 and type(sample["registrations"]) is int
                    and sample["registrations"] == 4, "missing predecessor quorum or personal registration")
        if expected == "final":
            paid_final(sample)
            require(sample["normalRightsExpired"] is True and sample["freshVss"] is True
                    and type(sample["newRoleCount"]) is int and sample["newRoleCount"] == 1
                    and sample["normalCommitteeStarted"] is True, "independent recovery did not return to service")
        if expected == "matched":
            roots = sample["roots"]
            require(type(roots) is dict and len(roots) >= 4 and all(text(node) for node in roots)
                    and all(identity(root) for root in roots.values()) and len(set(roots.values())) == 1,
                    "four matching restored roots required")
            for field in ("doubleStarts", "conflictingSignatures", "doubleSpends"):
                require(type(sample[field]) is int and sample[field] == 0, "non-unique restored transition")


def receipt_for(root, data, row):
    case = row["id"]
    name = row.get("timing") if case in ("C05", "D05") else row.get("receipt")
    pins = {item["path"]: item["sha256"] for item in row["evidence"]}
    require(text(name) and name in pins and len(pins) == len(row["evidence"]), f"{case} missing receipt or duplicate path")
    raw = (root / name).read_bytes()
    require(hashlib.sha256(raw).hexdigest() == pins.pop(name), f"{case} changed receipt")
    doc = json.loads(raw, object_pairs_hook=unique)
    if "sourceLedgerSha256" in data:
        require(name == data["suites"][doc["suite"]]["file"], "wrong suite file")
        doc = suites.extract(doc, data, case, root=root)
        if case == "C05":
            require(digest(data.get("launchSha256")), "missing launch pin")
            suites.verify_clock(root, data, doc)
    require(type(doc) is dict and doc["case"] == case and all(doc[k] == data[k] for k in
            ("session", "profile", "commit", "binarySha256")), f"{case} different session or candidate")
    require(doc["ordinary"] is True and all(doc[k] is False for k in (
        "accelerated", "manualIntervention", "simulated", "forcedWinner", "deadlinesChanged", "signatureBypass")),
        f"{case} diagnostic-only run")
    sources = doc["sources"]
    require(type(sources) is list and sources and len(sources) == len(pins)
            and {s["path"]: s["sha256"] for s in sources} == pins, f"{case} raw evidence not bound to receipt")
    if case in GROUPS:
        check_group(row, doc, pins)
    else:
        measured(case, doc, legacy=data["schema"] == matrix.LEGACY_SCHEMA,
                 w15=data.get("paidModelProfile") == "W15", expected_models=data.get("courtModels"))
    return doc


def reward_lineage(receipts):
    """Return the affected row and reason without hiding independent results."""
    award, payment, spend = (receipts.get(k) for k in ("C01","C03","C05"))
    issues = {}
    if award and payment and payment["awardBlock"] != award["awardBlock"]:
        issues["C03"] = ("FAIL", "別の受賞ブロックを決済")
    if spend:
        if ((award and spend["job"] != award["job"])
                or (payment and spend["reinvestedInput"] != payment["settledOutput"])):
            issues["C05"] = ("FAIL", "再投資の原資が不一致")
        elif not award or not payment or "C03" in issues:
            issues["C05"] = ("PARTIAL", "同一Jobの自然受賞から成熟決済までの照合が未成立")
    return issues


def audit(path, *, ready=False, close=False, complete=False):
    # Use the same checker, including independent C05 and D05 clock checks.
    original = path.read_bytes()
    report = matrix.audit(path, ready=ready, close=close or complete)
    data = json.loads(original, object_pairs_hook=unique)
    w15 = data.get("paidModelProfile") == "W15"
    require("paidModelProfile" not in data or (w15 and data["schema"] == matrix.SCHEMA), "unknown model scope")
    if "courtModels" in data:
        from paid_model_admission_fleet import BASE
        ids = data["courtModels"]
        require(len(ids) == len(set(ids)) == (5 if w15 else 6) and sorted(ids) == ids
                and all(identity(m) and m != BASE for m in ids), "different paid model scope")
    template = create(data["session"], data["commit"], data["binarySha256"], w15=w15)
    root = path.resolve().parent
    if data["schema"] == matrix.SCHEMA:
        require(data.get("suites") == template["suites"], "changed integrated suite plan")
    if "directGenesis" in data:
        require(data["schema"] == matrix.SCHEMA and identity(data["directGenesis"])
                and digest(data.get("launchSha256")), "missing direct Genesis plan")
        require(not any(row["status"] == "PASS" for row in data["cases"])
                or "sourceLedgerSha256" in data, "direct service needs the five observers")
    extra = data["tb1"]
    require(type(extra) is list and len(extra) == len(GROUPS), "missing TB1 groups")
    groups = {state: [] for state in matrix.STATES}
    for row, expected in zip(extra, template["tb1"], strict=True):
        require(all(row[k] == expected[k] for k in ("id", "cases", "expected")), "changed TB1 catalog")
        case, status = row["id"], row["status"]
        require(status in groups, f"{case} invalid status")
        groups[status].append(case)
        if ready or close or complete or status != "NOT_RUN":
            require(text(row["plan"]), f"{case} missing plan")
        if close or complete or status != "NOT_RUN":
            require(text(row["result"]), f"{case} missing observation or reason")
            require(status == "PASS" or text(row["next"]), f"{case} missing resumption condition")
        require(type(row["evidence"]) is list and (row["evidence"] or status not in ("PARTIAL", "FAIL", "PASS")),
                f"{case} missing evidence")
        for item in row["evidence"]:
            require(matrix.evidence_digest(root, item["path"]) == item["sha256"], f"{case} evidence digest mismatch")
    rows = data["cases"] + extra
    if ready or close or complete or any(row["status"] != "NOT_RUN" for row in rows):
        require(text(data["profile"]) and re.search(r"(?<![0-9a-zA-Z])"+data["commit"]+r"(?![0-9a-zA-Z])",
                                                    data["profile"]), "profile must include the fixed commit")
    receipts = {row["id"]: receipt_for(root, data, row) for row in rows if row["status"] == "PASS"}
    if "sourceLedgerSha256" in data and data["schema"] == matrix.SCHEMA:
        require(not reward_lineage(receipts), "missing or different reward lineage")
    elif {"C01", "C03", "C05"} <= receipts.keys():
        award, payment, reinvest = (receipts[k] for k in ("C01", "C03", "C05"))
        require(award["awardBlock"] == payment["awardBlock"] and award["job"] == reinvest["job"]
                and payment["settledOutput"] == reinvest["reinvestedInput"], "different reward lineage")
    if "sourceLedgerSha256" in data:
        require(matrix.evidence_digest(root, data["openingLedger"]) == data["sourceLedgerSha256"],
                "changed opening ledger")
        opening = json.loads((root/data["openingLedger"]).read_bytes(),object_pairs_hook=unique)
        require(all(opening.get(key) == data.get(key) for key in
                    ("directGenesis","launchSha256","commit","binarySha256","profile","session","courtModels","courtReceiptPolicy","paidModelProfile")),
                "changed launch or service scope")
        if "sharedTrace" in data:
            trace = data["sharedTrace"]
            require(matrix.evidence_digest(root, trace["path"]) == trace["sha256"], "changed shared trace")
        if "marketClockObservation" in data:
            from devnet_shared_trace import ROWS
            _, clock = suites.check_trace(root, data, data["sharedTrace"], ROWS)
            require(clock == data["marketClockObservation"], "changed market clock observation")
            report["marketClockObservation"] = clock
    if "directGenesis" in data and "D05" in receipts:
        suites.verify_direct_market(root, data, receipts["D05"])
    passed = report["allReportedPass"] and len(groups["PASS"]) == len(GROUPS)
    if passed:
        if data["schema"] == matrix.SCHEMA and "launchSha256" in data:
            require("sourceLedgerSha256" in data, "missing five-suite run evidence")
        if "sourceLedgerSha256" in data:
            report["overlapMs"] = suites.overlap(root, data)
        parity = compare(path, receipts["D11"]["index"], data["commit"])
        require(parity["profiles"]["devnet"]["binarySha256"] == data["binarySha256"], "different D11 binary")
    require(path.read_bytes() == original, "ledger changed during audit")
    return dict(report, commit=data["commit"], binarySha256=data["binarySha256"], tb1=groups,
                suites=suites.summary(rows, GROUPS), allReportedPass=passed,
                activationAuthorized=False, requiresEvidenceReview=True)


def ready_for_launch(path, manifest, *, launch_digest):
    raw = path.read_bytes()
    report = audit(path, ready=True)
    require(path.read_bytes() == raw, "ledger changed during launch review")
    require(report["commit"] == manifest["sourceCommit"]
            and report["binarySha256"] == manifest["nodeBinary"]["sha256"]
            and report["session"] == manifest["session"], "another Devnet session or candidate")
    data = json.loads(raw, object_pairs_hook=unique)
    if "directGenesis" in data:
        require(data["directGenesis"] == manifest["genesis"], "different direct Genesis")
    import devnet_court_traffic
    require((data.get("paidModelProfile") == "W15") == ("genesisModels" in manifest), "changed W15 scope")
    require(data.get("courtReceiptPolicy")==("original-contract-v1" if "courtModels" in data else None), "different Court payment scope")
    require(data.get("courtModels")==devnet_court_traffic.models(manifest)
            and ("courtModels" not in data or "directGenesis" in data), "different Court observation scope")
    require("sourceLedgerSha256" not in data, "closed suite snapshot cannot start a new session")
    require(digest(launch_digest) and data["launchSha256"] == launch_digest, "another launch manifest")
    require(len(report["groups"]["NOT_RUN"]) == len(matrix.IDS)
            and len(report["tb1"]["NOT_RUN"]) == len(GROUPS), "new launch requires a fresh ledger")
    return report


def bind_launch(data, plan, launch_digest, direct_genesis=None):
    """Bind an unstarted suite without replacing its original per-case procedures."""
    require(digest(launch_digest) and not set(data).intersection(
            ("launchSha256", "directGenesis", "courtModels", "courtReceiptPolicy", "sourceLedgerSha256")),
            "expected an unbound verification plan")
    require((plan["session"], plan["sourceCommit"], plan["nodeBinary"]["sha256"]) ==
            (data["session"], data["commit"], data["binarySha256"]), "launch candidate differs")
    require((data.get("paidModelProfile") == "W15") == ("genesisModels" in plan)
            and ("genesisModels" not in plan or direct_genesis is not None
                 and len(plan["genesisModels"]) == 5), "wrong W15 launch inventory")
    data["launchSha256"] = launch_digest
    if direct_genesis is not None:
        require(identity(direct_genesis) and direct_genesis == plan["genesis"]
                and plan["clock"] == {"mode":"wall"}, "expected direct Genesis of a pinned wall-clock launch")
        data["directGenesis"] = direct_genesis
        import devnet_court_traffic
        models = devnet_court_traffic.models(plan)
        if models:
            data["courtModels"] = models
            data["courtReceiptPolicy"] = "original-contract-v1"
            for row in data["cases"]:
                if row["id"] in devnet_court_traffic.CASES:
                    row["plan"] += f" court/traffic.json で{len(models)}モデル別に直接取得、公開要求、局所裁定、支払復元を照合。"


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    init = commands.add_parser("init")
    init.add_argument("path", type=Path)
    init.add_argument("--session", required=True)
    init.add_argument("--commit", required=True)
    init.add_argument("--binary-sha256", required=True)
    init.add_argument("--launch", type=Path, help="pin the exact ordinary paid launch manifest")
    init.add_argument("--direct-genesis", help="audit direct initial service on this Genesis (observation only)")
    check = commands.add_parser("check")
    check.add_argument("path", type=Path)
    for flag in ("ready", "close", "complete"):
        check.add_argument("--" + flag, action="store_true")
    args = parser.parse_args(argv)
    if args.action == "init":
        if args.launch:
            raw = args.launch.read_bytes()
            plan = json.loads(raw, object_pairs_hook=unique)
            data = create(args.session, args.commit, args.binary_sha256, w15="genesisModels" in plan)
            bind_launch(data, plan, hashlib.sha256(raw).hexdigest(), args.direct_genesis)
        else:
            require(args.direct_genesis is None, "direct Genesis requires a launch")
            data = create(args.session, args.commit, args.binary_sha256)
        with args.path.open("x", encoding="utf-8") as stream:
            json.dump(data, stream, ensure_ascii=False, indent=2)
            stream.write("\n")
        report = audit(args.path)
    else:
        report = audit(args.path, ready=args.ready, close=args.close, complete=args.complete)
    print(json.dumps(report, ensure_ascii=False))
    return int(args.action == "check" and args.complete and not report["allReportedPass"])


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, KeyError, TypeError, RuntimeError) as exc:
        print(f"invalid TB1 session: {exc}", file=sys.stderr)
        sys.exit(2)
