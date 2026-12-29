"""R29 local observation for one Claim. No registration, approval or vote.

Pass DIR PLAN_SHA INDEX_SHA. DIR holds ordinary JSON exports named by SHA256.
Pin the session plan independently. It names session, genesis, params, claim,
three peers (P2P ID to operator), controls (actor to audited control group),
and watches (observation ID to {actor,peer}). The index names plan, series
(paid-series-three-peer-v1) and watches (observation ID to CLI report SHA).
Each watcher uses mining paid-hex64 at the series pinned block with matching
slot, close_block, artifact, job, tokenizer and operation
{"stage":"observe_original","claim":...,"observation_id":...}. No output packet.

Labels alone do not prove independence. These counts describe only the frozen
exports and supplied control map. They neither establish honest participation
nor attest to other observers. Keep the original supervisor records separately.
"""
import argparse
import json
import re

from t13_market_measurements import EvidenceFiles, require, sha, text, uint


def ident(v):
    require(re.fullmatch("[a-f0-9]{128}", text(v)) and int(v, 16), "missing public identifier")
    return v


def decimal(v):
    require(re.fullmatch("0|[1-9][0-9]{0,19}", text(v)), "noncanonical count")
    return uint(int(v))


def only(rows, claim):
    matches = [r for r in rows if r["claim"] == claim]
    require(len(matches) == 1, "claim missing or repeated")
    return matches[0]


def quorum(contract):
    decision = contract["retainedDecision"]
    if decision is None:
        return None
    evidence = decision["admissionEvidence"]
    if not evidence or not evidence.get("quorum"):
        return None
    q = evidence["quorum"]
    opening = evidence["openingAuthority"]
    seats, needed, signed = (uint(q[k], True) for k in ("seats", "required", "signed"))
    require(evidence["action"] == "MODEL_ADMISSION" and q["yes"] is decision["yes"] is True
            and ident(q["decision"]) == decision["block"] and ident(q["anchor"]) == decision["anchor"]
            and ident(q["marker"]) == evidence["quorumMarker"] and ident(q["rosterMarker"]) == opening["marker"]
            and ident(q["authority"]) == opening["block"] and seats >= 4 and seats % 3 == 1
            and needed == 2 * (seats // 3) + 1 and needed <= signed <= seats, "wrong historical electorate")
    return q


def selected(row, plan):
    claim = ident(plan["claim"])
    require(row["profileChecked"] is True and row["genesis"] == ident(plan["genesis"]), "foreign series")
    decimal(row["importEpoch"])
    decimal(row["virtualGeneration"])
    job = only(row["seriesJobs"], claim)
    reward = only(row["claims"], claim)
    duty = job["claimDuties"]
    seat = duty["reviewSeat"]
    original = ident(job["originalBlock"])
    require(job["assignmentReconciled"] is True and reward["originalBlock"] == original == duty["originalBlock"]
            and seat["originalBlock"] == original and seat["claim"] == duty["claim"] == claim
            and uint(seat["selectedVerifierCount"]) == 1 and ident(seat["assignment"])
            and seat["stateParent"] == duty["stateParent"] == ident(row["stateParent"])
            and duty["stateRoot"] == ident(row["stateRoot"]), "different selected assignment")
    execution = reward["gc2Execution"]
    contract = execution["executionContract"]
    require(contract["originalBlock"] == original and contract["stateRoot"] == ident(row["innerStateRoot"]),
            "execution contract from another state")
    ticket = sha(execution["ticket"])
    roots = list(map(ident, execution["originalRoots"]))
    counts = execution["originalCounts"]
    require(len(roots) == len(counts) == 4 and all(decimal(n) > 0 for n in counts), "missing submitted work")
    return dict(claim=claim, original=original, close=ident(job["close"]), slot=str(uint(job["slot"])),
                pinnedBlock=ident(row["sink"]), stateParent=row["stateParent"], root=row["stateRoot"],
                genesis=row["genesis"], model=ident(execution["modelClass"]), artifact=ident(execution["modelRoot"]),
                descriptor=ident(execution["decoder"]), attempt=sha(job["containerAttempt"]), reviewSeat=seat,
                submitted=dict(roots=roots, counts=counts, ticket=ticket), quorum=quorum(contract))


def compare(plan, series, observations):
    require(series["kind"] == "paid-series-three-peer-v1" and series["readOnly"] is True
            and series["spendingAuthorized"] is False and series["comparison"]["status"] == "sameSnapshot",
            "missing selected agreement")
    peers = plan["peers"]
    rows = series["observers"]
    require(len(rows) == len(peers) == 3 and {text(r["observerPeer"]) for r in rows} == set(peers),
            "missing or repeated pinned node")
    cuts = [selected(row, plan) for row in rows]
    require(cuts[0] == cuts[1] == cuts[2], "different Original, committee or decision")
    cut = cuts[0]
    vote = cut.pop("quorum")
    original = cut.pop("submitted")
    seat = cut["reviewSeat"]
    groups = plan["controls"]
    group = lambda actor: text(groups[text(actor)])
    excluded = {group(ident(seat[k])) for k in ("selectedActor", "excludedMiner")}
    if seat.get("excludedProducer") is not None:
        excluded.add(group(ident(seat["excludedProducer"])))
    require(set(observations) == set(plan["watches"]), "incomplete observer inventory")
    monitors = set()
    different = []
    for label, report in observations.items():
        binding = plan["watches"][ident(label)]
        peer = text(binding["peer"])
        require(report["kind"] == "paid-original-observation-v1" and report["readOnly"] is True
                and report["approval"] is False and report["observationId"] == label
                and report["peer"] == peer and report["params"] == sha(plan["params"])
                and all(report[k] == v for k, v in cut.items()), "different observation or selected source")
        require(peer in peers, "watcher node was not observed")
        node = next(r for r in rows if r["observerPeer"] == peer)
        require(report["importEpoch"] == node["importEpoch"], "watcher crossed a local import")
        comparison = report["comparison"]
        replay = comparison["replayed"]
        require(set(replay) == {"roots", "counts", "ticket"} and sha(replay["ticket"])
                and len(replay["counts"]) == len(replay["roots"]) == 4
                and all(ident(r) for r in replay["roots"]) and all(decimal(n) > 0 for n in replay["counts"]),
                "incomplete replay")
        require(comparison["submitted"] == original and type(comparison["countsValid"]) is bool
                and comparison["matches"] is (comparison["countsValid"] and replay == original),
                "replay result detached from Original")
        if not comparison["matches"]:
            different.append(label)
        who = group(binding["actor"])
        if who not in excluded:
            monitors.add(who)
    return dict(session=text(plan["session"]), claim=cut["claim"], pinnedBlock=cut["pinnedBlock"],
                scope="localExportsAndSuppliedControlMap", selectedVerifierCount=1,
                pinnedNodeCount=len(peers), nodeControlGroups=len({group(a) for a in peers.values()}),
                observedExternalWatcherGroups=len(monitors) if observations else None,
                observationCount=len(observations), differingReplays=sorted(different),
                retainedModelQuorum=vote, authorizesApproval=False, independenceVerified=False)


def read(directory, plan_sha, index_sha):
    files = EvidenceFiles(directory)
    get = lambda h: files.read(h, parsed=True, max_bytes=1 << 20)
    plan, index = get(plan_sha), get(index_sha)
    require(index["plan"] == plan_sha and len(index["watches"]) <= 4096, "different or oversized inventory")
    series = files.read(index["series"], parsed=True, max_bytes=64 << 20)
    require(type(index["watches"]) is dict and type(plan["watches"]) is dict, "invalid watch inventory")
    report = compare(plan, series, {k: files.read(h, parsed=True, max_bytes=16 << 10) for k, h in index["watches"].items()})
    return dict(report, plan=plan_sha, index=index_sha)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("directory", "plan", "index"):
        parser.add_argument(name)
    args = parser.parse_args()
    try:
        print(json.dumps(read(args.directory, args.plan, args.index), sort_keys=True))
    except (OSError, ValueError, LookupError, TypeError, StopIteration, RecursionError) as err:
        raise SystemExit(f"HOLD: {err}") from err
