"""Evaluate five concurrent observers of one isolated run. No launch or signing."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import json
import os
from pathlib import Path
from tempfile import NamedTemporaryFile

import devnet_verification as matrix
from devnet_verification import require, text, unique
from devnet_tb1_handover import identity

KIND = "devnet-suite-v1"
# Single owner per ID. Other suites can depend on that result without rerunning it.
SUITES = {
    "mining": ("無人採掘", "A01 A02 A03 A04 A05 A06 A07 A08 B09 B11 B15"),
    "rewards": ("報酬循環", "C01 C02 C03 C04 C05 C06 C07"),
    "recovery": ("自律復旧", "A09 A10 A11 A12 A13 B06 B07 B08 B12 B13 intent promotion handover recovery halt restore"),
    "market": ("市場・経済", "B10 D01 D02 D03 D04 D05 D06 D07 D08 D09"),
    "combined": ("総合運転", "B01 B02 B03 B04 B05 B14 D10 D11"),
}
ALSO = {"combined": ["A05", "C05", "D03", "D05"]}
# Named observations are references into the raw evidence, never a suite-wide PASS.
SIGNALS = {
    "A01": "genesis recovery delegatedFees restartedEight", "A02": "jointReady firstPaidJob",
    "A03": "exec ticket inference original", "A04": "panel fullReplay g14 final",
    "A05": "peerAgreement continuousFinals court", "A06": "ordinaryInputs ordinaryClock",
    "A07": "blueGap daaStall propagation safeStop", "A08": "deadlines inclusion release",
    "A09": "handovers seventhReady", "A10": "otherCandidate automaticSigning",
    "A11": "selectedSuccessor lateRejection", "A12": "disconnect quorumLoss recovery",
    "A13": "restart reorg ibd assets", "B01": "admission sixConcurrentModels marketOverlap",
    "B02": "initialAllocation ordinaryAllocation rejectedRelease", "B03": "equalShares exclusions rollback",
    "B04": "concurrentReservations release", "B05": "independentFunds parallelJobs",
    "B06": "allSeatsOffline paidFinal", "B07": "singleRecovery rollback halt",
    "B08": "restart lostResponse reorg noDuplicate", "B09": "offlinePanel missingMaterial deadlines",
    "B10": "disclosure challenge court refund", "B11": "contract quorum credit",
    "B12": "checkpoint replay signerExclusion", "B13": "reorg gc prunedIBD archivalIBD",
    "B14": "serialParallelParity load", "B15": "inferenceIntervals heartbeat",
    "C01": "naturalAward acceptedAward ticketConsumed", "C02": "parallelAwards consecutiveAwards merge",
    "C03": "locked maturity settlement rejectedClaims", "C04": "distribution positions balances",
    "C05": "continuous reinvestment nextJob lowActivity", "C06": "reorg restoredAssets noDoubleSpend",
    "C07": "liability retention outstanding", "D01": "listing auctions continuousBook",
    "D02": "orders cancellations fills refunds", "D03": "signedTrades positions rollback",
    "D04": "marketLoad miningOverlap restoredPeers", "D05": "rateClock burn reservation issuance rollingLimit",
    "D06": "incentives marketComparison", "D07": "signatures keyChange oldHistory",
    "D08": "courtRecovery burn rollback", "D09": "metadata approval distribution",
    "D10": "clients participation display", "D11": "networkParity legacyContracts",
}
# Only these subchecks can use the same candidate's regression evidence alone.
REGRESSION = {"A08": "deadlines", "A11": "lateRejection", "B09": "deadlines", "C03": "rejectedClaims",
              "C04": "distribution", "D05": "rollingLimit", "D07": "signatures",
              "D10": "display", "D11": "legacyContracts"}


def signals(case, w15):
    if w15 and case == "B01":
        return ["admission", "fiveConcurrentModels", "marketOverlap"]
    return SIGNALS[case].split()


def plan(groups, *, w15=False):
    ids = [k for _, cases in SUITES.values() for k in cases.split()]
    require(len(ids) == len(set(ids)) and set(ids) == set(matrix.IDS) | set(groups)
            and set(SIGNALS) == set(matrix.IDS), "incorrect five-suite catalog")
    return {name: dict(title=title, cases=cases.split(), shared=ALSO.get(name, []),
                       file=f"suites/{name}.json",
                       signals={k: signals(k, w15) for k in cases.split() if k in SIGNALS},
                       regression={k: REGRESSION[k] for k in cases.split() if k in REGRESSION})
            for name, (title, cases) in SUITES.items()}


def summary(rows, groups):
    status = {row["id"]: row["status"] for row in rows}
    reports = {}
    for name, spec in plan(groups).items():
        counts = {k: status[k] for k in spec["cases"] + spec["shared"]}
        pending = [k for k, v in counts.items() if v != "PASS"]
        reports[name] = dict(title=spec["title"], cases=spec["cases"], shared=spec["shared"],
                             pending=pending, passed=not pending,
                             failed=[k for k, v in counts.items() if v == "FAIL"])
    return reports


def verify_live(case, doc):
    from tb1_session import paid_final
    if case == "A05":
        pair = doc["finals"]
        require(type(pair) is list and len(pair) == 2, "need consecutive paid Finals")
        for item in pair:
            paid_final(item)
            observed = item["peers"]
            require(type(observed) is dict and len(observed) == 8 and all(text(k) for k in observed)
                    and all(v == [item["claim"], item["finalBlock"]] for v in observed.values()),
                    "unmatched paid Final across eight peers")
        require(pair[0]["peers"].keys() == pair[1]["peers"].keys()
                and all(pair[0][k] != pair[1][k] for k in ("job", "claim", "finalBlock"))
                and pair[1]["previousFinal"] == pair[0]["finalBlock"], "broken Final sequence")
    elif case in ("A13", "C06"):
        require(identity(doc["assetsBefore"]) and doc["assetsBefore"] == doc["assetsRestored"]
                and identity(doc["oldTip"]) and identity(doc["newTip"]) and doc["oldTip"] != doc["newTip"]
                and type(doc["doubleSpends"]) is int and doc["doubleSpends"] == 0, "missing restored assets")
    elif case == "B01":
        from paid_model_admission_fleet import BASE
        require(all(item["model"] != BASE for item in doc["paidModels"]), "BASE is recovery only")
        intervals = [item["activeMs"] for item in doc["paidModels"]] + [doc["marketActiveMs"]]
        require(all(type(x) is list and len(x) == 2 and all(type(t) is int and t >= 0 for t in x)
                    for x in intervals) and max(x[0] for x in intervals) < min(x[1] for x in intervals),
                "market and all paid workers did not overlap")


def extract(bundle, data, case, *, root):
    """Validate a single case in a shared file. Called again on every audit."""
    name = bundle["suite"]
    require(bundle["kind"] == KIND and case in SUITES[name][1].split()
            and data["schema"] == matrix.SCHEMA and bundle["ledgerSha256"] == data["sourceLedgerSha256"],
            "wrong suite or opening ledger")
    require(all(bundle[k] == data[k] for k in ("session", "profile", "commit", "binarySha256")),
            "different suite session or candidate")
    doc = bundle["observations"][case]
    require(doc["case"] == case and doc["mode"] == "live" and "status" not in doc, "expected live measurements")
    pins = {s["path"] for s in doc["sources"]}
    if case in SIGNALS:
        events = doc["signals"]
        require(set(events) == set(signals(case, data.get("paidModelProfile") == "W15")), "missing or unexpected measurements")
        for key, sample in events.items():
            require(sample["source"] in pins and sample["ok"] is True, "unverified measurement "+key)
            require(sample["mode"] == "live" or (sample["mode"] == "regression" and key == REGRESSION.get(case)),
                    "real operation required for "+key)
            if sample["mode"] == "regression":
                import devnet_regression
                devnet_regression.verify(root, data, doc, key, sample)
    verify_live(case, doc)
    if "directGenesis" in data:
        import devnet_genesis_service
        devnet_genesis_service.verify(root, data, bundle, doc)
        import devnet_court_traffic
        devnet_court_traffic.verify(root, data, bundle, doc)
    if case == "A05":
        require(set(doc["finals"][0]["peers"]) == set(bundle["peers"]), "different live Final observers")
    return doc


def overlap(root, data):
    """Bind the five observers to one fleet and a common live interval."""
    from tb1_paid_limits import _load
    start = _load(root/"paid-session-clock/operation.json")
    require(start["session"] == data["session"] and start["launchSha256"] == data["launchSha256"]
            and start["sessionSeconds"] == matrix.RUN_SECONDS and identity(start["genesis"]),
            "different operation clock")
    begin = start["monotonicNs"] // 1_000_000
    end = begin + matrix.RUN_MS
    peers, models = None, None
    for name, spec in data["suites"].items():
        matrix.evidence_digest(root,spec["file"])
        doc = json.loads((root/spec["file"]).read_bytes(), object_pairs_hook=unique)
        require(doc["kind"] == KIND and doc["ledgerSha256"] == data["sourceLedgerSha256"]
                and all(doc[k] == data[k] for k in ("session","profile","commit","binarySha256")),
                "different observer run")
        group, window = doc["peers"], doc["activeMs"]
        require(doc["suite"] == name and doc["genesis"] == start["genesis"] and type(group) is list
                and len(group) == 8 and all(text(p) for p in group) and len(set(group)) == 8
                and (peers is None or set(group) == peers), "different live fleet")
        require(type(window) is list and len(window) == 2 and all(type(t) is int and t >= 0 for t in window),
                "missing observer window")
        peers = set(group)
        begin, end = max(begin, window[0]), min(end, window[1])
        if name == "combined":
            models = doc["observations"]["B01"]
    for left, right in [item["activeMs"] for item in models["paidModels"]] + [models["marketActiveMs"]]:
        begin, end = max(begin, left), min(end, right)
    require(begin < end, "five observers, all paid models and market did not overlap")
    return [begin, end]


def verify_clock(root, data, receipt):
    """Require the launcher's original operation and expiry sample on paid runs."""
    from tb1_paid_limits import NS, _json, _load
    start = "paid-session-clock/operation.json"
    end = f"paid-session-clock/elapsed-{matrix.RUN_SECONDS}.json"
    paths = {item["path"] for item in receipt["sources"]}
    require({start, end} <= paths, "missing original 12-hour clock evidence")
    op, sample = _load(root/start), _load(root/end)
    require(sample["operationSha256"] == sha256(_json(op)).hexdigest()
            and sample["launchSha256"] == op["launchSha256"] == data["launchSha256"]
            and sample["session"] == op["session"] == data["session"]
            and sample["genesis"] == op["genesis"] and identity(op["genesis"])
            and sample["sessionSeconds"] == op["sessionSeconds"] == matrix.RUN_SECONDS
            and sample["elapsedNs"] == sample["observedWallNs"] - op["wallNs"]
            and min(sample["elapsedNs"], sample["monotonicElapsedNs"]) >= matrix.RUN_SECONDS * NS
            and receipt["startMs"] == op["monotonicNs"] // 1_000_000
            and receipt["endMs"] == (op["monotonicNs"] + sample["monotonicElapsedNs"]) // 1_000_000
            and op["genesis"] == data.get("directGenesis", op["genesis"])
            and sample["resumed"] is False and type(sample["workers"]) is list
            and all(status is None or type(status) is int and status == 0 for status in sample["workers"])
            and sample["nodes"] == [None]*8 and sample["firstFinalObserved"] is True,
            "clock, fleet or first Final mismatch")


def check_trace(root, data, trace, rows):
    from devnet_market_clock import MarketWindow
    name = trace['path']
    require(matrix.evidence_digest(root, name) == trace['sha256'], 'changed shared observations')
    with (root/name).open('rb') as stream:
        head = json.loads(next(stream), object_pairs_hook=unique)
        require(head['ledgerSha256'] == data['sourceLedgerSha256'] and head['session'] == data['session']
                and head['launchSha256'] == data['launchSha256'] and head['qualification'] is False
                and len(head['peers']) == len(set(head['peers'])) == 8, 'different live trace')
        from tb1_paid_limits import NS, _load
        op = head.get('operation')
        if op is not None:
            from protected_claim_observation import unsigned
            duration = matrix.RUN_SECONDS * NS
            last, wall = unsigned(op['monotonicNs']), unsigned(op['wallNs'])
            require(last < unsigned(head['untilNs']) <= last + duration
                    and unsigned(head['wallStopNs']) == wall + duration, 'different original observation window')
            if 'directGenesis' in data:
                require(op == _load(root/'paid-session-clock/operation.json')
                        and op['sessionSeconds'] == matrix.RUN_SECONDS
                        and op['session'] == data['session'] and op['launchSha256'] == data['launchSha256']
                        and op['genesis'] == head['genesis'] == data['directGenesis'], 'unrelated market clock')
        clock = MarketWindow(head)
        counts = {case: 0 for case in rows}
        sample = {}
        for line in stream:
            require('counts' not in sample, 'repeated shutdown record')
            sample = json.loads(line, object_pairs_hook=unique)
            require(type(sample) is dict, 'invalid shared observation')
            if 'values' in sample:
                nodes = sample['observers']
                require(len(nodes) == 8 and {n['peer'] for n in nodes} == set(head['peers'])
                        and all(n['genesis'] == head['genesis'] for n in nodes), 'different shared observers')
                if op is not None:
                    require(last <= unsigned(sample['startedNs']) <= unsigned(sample['observedNs']) <= head['untilNs']
                            and wall <= unsigned(sample['startedWallNs']) <= unsigned(sample['observedWallNs']) <= head['wallStopNs'],
                            'market sample outside the original operation')
                    last, wall = sample['observedNs'], sample['observedWallNs']
                clock.observe(sample)
                for case, (field, _, _) in rows.items():
                    counts[case] += int(field in sample['values'])
        if op is not None:
            require(unsigned(sample['stoppedNs']) >= last, 'market sample after stop')
        require(counts == sample['counts'] and ('counts' not in trace or counts == trace['counts']),
                'incomplete shared observations')
    report = clock.report()
    if op is not None:
        report.update(operationBound=True, peers=sorted(head['peers']))
    return counts, report


def verify_direct_market(root, data, doc):
    """A timing receipt cannot extend a shorter observed RateClock segment."""
    report = data.get('marketClockObservation', {})
    best = report.get('longest')
    require(report.get('operationBound') is True and best and 'sharedTrace' in data
            and best['startMs'] <= doc['startMs'] < doc['endMs'] <= best['endMs']
            and best['fullPeriods'] >= matrix.MARKET_CYCLES
            and best['observedBoundaries'] >= doc['cycles'], 'insufficient shared market interval')
    bundle = json.loads((root/data['suites']['market']['file']).read_bytes(), object_pairs_hook=unique)
    require(sorted(bundle['peers']) == report['peers'], 'different market observers')


def collect(path, output, *, interrupted=False, trace=None):
    """Build a new audit snapshot without rewriting the launch ledger or raw reports."""
    import tb1_session as session
    raw = path.read_bytes()
    data = json.loads(raw, object_pairs_hook=unique)
    root = path.resolve(strict=True).parent
    require(output.parent.resolve(strict=True) == root and not os.path.lexists(output), "use a new sibling result")
    session.audit(path, ready=True)
    rows = data["cases"] + data["tb1"]
    require("sourceLedgerSha256" not in data and all(x["status"] == "NOT_RUN" and not x["evidence"] for x in rows),
            "need an unused opening ledger")
    data["openingLedger"] = path.name
    data["sourceLedgerSha256"] = sha256(raw).hexdigest()
    catalog = plan(session.GROUPS, w15=data.get("paidModelProfile") == "W15")
    by_id = {x["id"]: x for x in rows}

    def read_suite(name):
        spec = catalog[name]
        file = spec["file"]
        for case in spec["cases"]:
            row = by_id[case]
            row["result"] = row["result"] or "統合試験の実測なし"
            row["next"] = row["next"] or f"{file} の {case} を同一候補・同一会期の原本で再照合"
        if not os.path.lexists(root/file):
            return
        try:
            pin = dict(path=file, sha256=matrix.evidence_digest(root, file))
            blob = (root/file).read_bytes()
            bundle = json.loads(blob, object_pairs_hook=unique)
            require(sha256(blob).hexdigest() == pin["sha256"] and bundle["suite"] == name
                    and bundle["kind"] == KIND and bundle["ledgerSha256"] == data["sourceLedgerSha256"]
                    and all(bundle[k] == data[k] for k in ("session", "profile", "commit", "binarySha256"))
                    and type(bundle["observations"]) is dict and set(bundle["observations"]) <= set(spec["cases"]),
                    "unexpected suite contents")
        except (KeyError, TypeError, ValueError, OSError) as exc:
            for case in spec["cases"]:
                by_id[case].update(status="BLOCKED", result=f"{name} 記録不備 {exc}")
            return
        for case, doc in bundle["observations"].items():
            row = by_id[case]
            key = "timing" if case in ("C05", "D05") else "receipt"
            try:
                require(type(doc) is dict, "invalid observation")
                if doc.get("status") in ("NOT_RUN", "BLOCKED", "PARTIAL", "FAIL"):
                    require(text(doc["result"]) and text(doc["next"]), "missing reason or resumption")
                    sources = doc.get("sources", [])
                    require(type(sources) is list, "invalid diagnostic sources")
                    for item in sources:
                        require(matrix.evidence_digest(root, item["path"]) == item["sha256"], "changed raw evidence")
                    row.update(status=doc["status"], result=doc["result"], next=doc["next"], evidence=[*sources, pin])
                    continue
                if interrupted:
                    row.update(status="BLOCKED", result="運転中断のため無人合格の対象外", evidence=[pin])
                    continue
                require(type(doc["sources"]) is list, "missing source inventory")
                for source in doc["sources"]:
                    require(matrix.evidence_digest(root, source["path"]) == source["sha256"], "changed raw evidence")
                candidate = dict(row, status="PASS", result=f"{name} 実測照合", evidence=[*doc["sources"], pin],
                                 **{key: file})
                session.receipt_for(root, data, candidate)
                if key == "timing":
                    matrix.check_duration(root, data, candidate)
                row.update(candidate)
            except (KeyError, ValueError, TypeError, OSError, IndexError) as exc:
                row.update(status="FAIL", result=f"{name}/{case} {exc}", evidence=[pin])

    with ThreadPoolExecutor(max_workers=5) as pool:
        list(pool.map(read_suite, catalog))
    if trace is not None:
        # An observation is never enough to grant PASS. Keep explicit
        # failures, interruptions and suite evidence in preference to it.
        from devnet_shared_trace import ROWS
        pin = {key: trace[key] for key in ('path', 'sha256')}
        try:
            counts, market = check_trace(root, data, trace, ROWS)
        except (OSError, KeyError, ValueError, TypeError, StopIteration) as exc:
            for case in ROWS:
                row = by_id[case]
                if row['status'] == 'NOT_RUN' and not row['evidence']:
                    row.update(status='BLOCKED', result=f'共通原本を照合できない {type(exc).__name__}',
                               next='同一会期の8台の原本、起動台帳と保存時のハッシュを照合')
        else:
            data['sharedTrace'] = pin
            data['marketClockObservation'] = market
            for case, (_, message, resume) in ROWS.items():
                row = by_id[case]
                if counts[case] and row['status'] == 'NOT_RUN' and not row['evidence']:
                    if case == 'D05':
                        longest = market['longest']
                        message += (f"。最長区間 {longest['durationMs']} ms、120秒単位で {longest['fullPeriods']} 周期分"
                                    f"。周期の欠落 {market['gaps']} 回、巻戻し {market['rollbacks']} 回、取込世代の変更 {market['importChanges']} 回")
                    row.update(status='PARTIAL', result=f"{message}（8台一致 {counts[case]}回）",
                               next=resume, evidence=[pin])
    if "directGenesis" in data and by_id["D05"]["status"] == "PASS":
        try:
            verify_direct_market(root, data, session.receipt_for(root, data, by_id["D05"]))
        except (KeyError, TypeError, ValueError, OSError) as exc:
            by_id["D05"].update(status="FAIL", result=f"市場の共通原本 {exc}",
                                next="同じ8台で運転枠内の連続360周期と合意時計を照合")
    # Preserve independent results when a cross-suite lineage or the final
    # three-network comparison is inconsistent.
    receipts = {k:session.receipt_for(root, data, by_id[k]) for k in ("C01","C03","C05")
                if by_id[k]["status"] == "PASS"}
    for case, (status, reason) in session.reward_lineage(receipts).items():
        by_id[case].update(status=status, result=reason,
                           next="同一会期の受賞ブロック、成熟決済出力と後続Jobの支出入力を再照合")
    if by_id["B01"]["status"] == "PASS" and any(not os.path.lexists(root/v["file"]) for v in catalog.values()):
        by_id["B01"].update(status="PARTIAL", result="5試験の同時稼働を確認する原本が不足")
    elif by_id["B01"]["status"] == "PASS":
        try:
            overlap(root, data)
        except (KeyError, ValueError, TypeError, OSError) as exc:
            by_id["B01"].update(status="FAIL", result=f"並行運転 {exc}")
    if by_id["D11"]["status"] == "PASS" and not all(row["status"] == "PASS" for row in rows):
        by_id["D11"].update(status="PARTIAL", result="他の必須項目が未達のため網別の最終照合を保留")
    with NamedTemporaryFile(dir=root, mode="w", encoding="utf-8") as tmp:
        def write():
            tmp.seek(0)
            tmp.truncate()
            json.dump(data, tmp, ensure_ascii=False, indent=2, allow_nan=False)
            tmp.flush()
        write()
        # D11 compares complete network histories only after all the other
        # rows have passed. Retain the remaining evidence if parity fails.
        if all(row["status"] == "PASS" for row in rows):
            try:
                doc = session.receipt_for(root, data, by_id["D11"])
                parity = session.compare(Path(tmp.name), doc["index"], data["commit"])
                require(parity["profiles"]["devnet"]["binarySha256"] == data["binarySha256"],
                        "different D11 binary")
            except (KeyError, ValueError, TypeError, OSError, IndexError, RuntimeError) as exc:
                by_id["D11"].update(status="FAIL", result=f"D11 {exc}")
                write()
        report = session.audit(Path(tmp.name), close=True)
        os.link(tmp.name, output)
    return report


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("ledger", type=Path)
    cli.add_argument("output", type=Path)
    args = cli.parse_args()
    result = collect(args.ledger, args.output)
    print(json.dumps(result, ensure_ascii=False))
    raise SystemExit(0 if result["allReportedPass"] else 1)
