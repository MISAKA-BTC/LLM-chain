"""Cross-check the stopped isolated run. This does not qualify a public network."""


def require(value, message):
    if not value:
        raise ValueError(message)


def paired_evidence(genesis, commit, completed, report, stages, cadence):
    evidence = report["evidence"]
    timing = report["paidInferenceTiming"]
    require(genesis == completed["genesis"] == evidence["genesis"] == stages["genesis"]
            and commit == completed["sourceCommit"] == report["timingSourceCommit"]
            and report["outcome"] == "four_node_award_overlap"
            and report["observationNodeIndexes"] == [0, 1, 2, 3]
            and len(report["peers"]) == len({p["node"] for p in report["peers"]}) == 4,
            "run identity or four-peer review differs")
    require(stages["verified"] is True and stages["missing"] == []
            and len(stages["claims"]) == len(timing["jobs"]) == completed["freshClaims"] == 2,
            "missing Claim stage evidence")
    for field in ("execClose", "finalMarker", "work", "source", "award"):
        first, second = evidence["first"][field], evidence["second"][field]
        require(first and second and first != second, f"missing or reused {field}")
    starts, claims, jobs = [], [], []
    for i, key in enumerate(("first", "second")):
        award, row, job = evidence[key], stages["claims"][i], timing["jobs"][i]
        require(award["claim"] and award["reservation"] and award["claim"] == row["claim"] == job["claim"]
                and award["reservation"] == job["job"] and job["qualifiedAttempts"]
                and job.get("execClose", award["execClose"]) == award["execClose"]
                and award["slot"] == row["slot"] == i and award["award"] == job["award"]
                and award["finalMarker"] == job["finalMarker"], "award, slot or measured attempt differs")
        replay, final, block = (row["receipts"][name] for name in ("replay", "final", "award"))
        require(all(t["claim"] == row["claim"] and t["originalBlock"] == award["original"]
                    and t["slot"] == i for t in (replay, final, block))
                and replay["outcome"] == "g14_approved" and replay["packetPresent"] is True
                and replay["workerActor"] == replay["actor"] == award["actor"]
                and replay["approvalBlock"] == final["approvalBlock"] == award["approval"]
                and final["outcome"] == "public_final" and final["finalDaa"] == award["finalDaa"]
                and final["finalMarker"] == block["finalMarker"] == award["finalMarker"]
                and block["outcome"] == "palw_awarded" and block["awardBlock"] == award["award"]
                and block["reservation"] == job["job"] and block["sourceBlock"] == award["source"]
                and block["work"] == award["work"] and block["execClose"] == award["execClose"],
                "selected worker receipts differ from native award")
        lock = row["rewardCustody"]
        require(row["rewardLockedAtOverlap"] is True and lock == award["economics"]["custody"]
                and lock["custody"] == "locked" and lock["spendable"] is False
                and lock["awardDaa"] == award["awardDaa"] and lock["awardBlue"] == award["awardBlue"]
                and lock["fundedRewardSompi"] == award["economics"]["coinbase"] > 0, "missing reward lock")
        starts.append(job["firstInferenceStartNs"])
        claims.append(row["claim"])
        jobs.append(job["job"])
    require(len(set(claims)) == len(set(jobs)) == 2 and evidence["first"]["awardBlue"] < evidence["second"]["awardBlue"]
            and evidence["first"]["registrationBlue"] < evidence["second"]["registrationBlue"],
            "not two distinct ordered awards")
    require(all(type(n) is int and n > 0 for n in starts)
            and timing == completed["inferenceTiming"] and timing["bootId"] == cadence["bootId"] and timing["bootId"]
            and timing["clock"] == cadence["clock"] == "CLOCK_MONOTONIC"
            and timing["chainClockMode"] == completed["clockMode"] == "accelerated"
            and timing["wallClockQualification"] is report["wallClockQualification"] is False
            and completed["realWallClockNetworkQualification"] is False
            and timing["targetSeconds"] == cadence["targetSeconds"] == 600
            and starts == [cadence["firstInferenceStartNs"], cadence["secondInferenceStartNs"]]
            and timing["intervalNs"] == cadence["intervalNs"] == starts[1] - starts[0] > 0,
            "inference start clocks or interval differ")
    within = starts[1] - starts[0] <= 600_000_000_000
    # Old stopped sessions can carry a recorded cadence-only failure.
    # Preserve their verdicts. A measured slow pair in a new run is valid.
    passed = completed["acceptancePassed"]
    legacy = "intervalPolicy" not in timing
    require((legacy and passed is within or timing.get("intervalPolicy") == "measurement-only" and passed is True)
            and timing["within600Seconds"] is within
            and cadence["accepted"] is passed and type(passed) is bool
            and completed["unassistedSuccessfulRuns"] == int(passed)
            and ((passed and completed["status"] == "TWO_FRESH_CLAIM_UNATTENDED_FUNCTIONAL_RUN_PASSED")
                 or (not passed and completed["status"] == "TWO_AWARDS_CADENCE_FAILED")),
            "conflicting session verdict or duration measurement")
    return dict(claims=claims, jobs=jobs, startsNs=starts, intervalNs=starts[1]-starts[0],
                within600Seconds=within, recordedAcceptancePassed=passed)


def stopped_settlements(control, workers, completed, report, *, attempts=()):
    """Verify the archived pair and the observation sealed at shutdown, without replaying a peer."""
    import hashlib
    import json
    import re

    directory = workers / "reward-observations"
    marker = workers / "settlement-observation.json"
    policy = report.get("timingProfile", {}).get("settlementPolicy")
    required = getattr(control, "REQUIRED_SETTLEMENT_POLICY", None)
    if required is not None:
        require(required == policy == "two-job-v1", "missing or changed settlement policy")
    if (policy is None and "settlementPolicy" not in completed and "settlementReport" not in completed
            and not directory.exists() and not marker.exists()):
        return "UNOBSERVED", []
    from paid_model_settlement import checked_parent_daa, compare_award, individual_assignments, record_award
    from paid_autonomous_four import journal_digest
    from protected_claim_observation import hash64, unsigned

    require(policy == completed.get("settlementPolicy") == "two-job-v1"
            and "settlementReport" in completed and directory.is_dir() and not directory.is_symlink()
            and not (directory / "truncated.json").exists(), "missing or truncated settlement report")
    summary = control.read(marker)
    name = summary["record"]["file"]
    require(re.fullmatch(r"[0-9]{3}\.json", name), "invalid observation name")
    path = directory / name
    require(path.is_file() and not path.is_symlink() and path.stat().st_size <= 16 << 20
            and completed["settlementReport"] == dict(path=str(path), sha256=control.digest(path))
            and summary["record"]["sha256"] == completed["settlementReport"]["sha256"],
            "changed settlement observation")
    row = control.read(path)
    start_path, manifest_path = directory / "start.json", workers / "manifest.json"
    start, manifest = control.read(start_path), control.read(manifest_path)
    canonical = json.dumps(manifest, sort_keys=True).encode()
    miners = [w for w in manifest["workers"] if w["command"] == "mine-paid-series"]
    require(len(miners) == 1 and miners[0]["modelIds"] == [start["model"]]*2
            and miners[0]["manifest"]["sha256"] == start["seriesSha256"]
            and start["launchManifestCanonicalSha256"] == hashlib.sha256(canonical).hexdigest()
            and start["workerSha256"] == manifest["workerBinary"]["sha256"]
            and start["sourceCommit"] == manifest["sourceCommit"] == completed["sourceCommit"]
            and start["genesis"] == manifest["genesis"] == completed["genesis"]
            and start["workerStartBlock"] == row["workerStartBlock"]
            and row["startSha256"] == control.digest(start_path) and start["observers"] == row["observers"]
            and sorted(n[0] for n in row["observers"]) == row["peerIds"],
            "changed launch manifest or reward observers")
    cp = row["checkpoint"]
    require(0 < unsigned(row["readCompletedNs"]) < unsigned(row["deadlineNs"]) and unsigned(cp["daa"]) <= 2034,
            "settlement outside original window")
    profile = report["timingProfile"]
    if (getattr(control, "REQUIRED_WORKER_WINDOW", None) is not None or "workerWindow" in profile
            or "workerWindow" in start or "nativeReadCompletedNs" in row):
        require(profile.get("workerWindow") == getattr(control, "REQUIRED_WORKER_WINDOW", "paired-clocks-v1")
                == "paired-clocks-v1" and isinstance(start.get("workerWindow"), dict), "missing worker window")
        window = start["workerWindow"]
        timing = report["paidInferenceTiming"]
        # Compare only values from the same clock domain. Both timestamps at
        # settlement are sampled after the peer reads have returned.
        first, second = (unsigned(job["firstInferenceStartNs"]) for job in timing["jobs"])
        require(window["bootId"] and window["bootId"] == timing["bootId"] and timing["clock"] == "CLOCK_MONOTONIC"
                and 0 < unsigned(window["controllerStartNs"]) < row["readCompletedNs"]
                and unsigned(window["deadlineNs"]) == row["deadlineNs"]
                and 0 < unsigned(window["nativeStartNs"]) <= first < second < unsigned(row["nativeReadCompletedNs"])
                and unsigned(window["blue"]) < unsigned(report["evidence"]["first"]["registrationBlue"])
                < unsigned(report["evidence"]["second"]["registrationBlue"]),
                "reward or registrations outside worker window")
        by_id = {a["attemptId"]: a for a in attempts}
        require(len(by_id) == len(attempts), "duplicate miner attempt")
        for job in timing["jobs"]:
            require(job["qualifiedAttempts"], "missing qualified attempts")
            for identifier in job["qualifiedAttempts"]:
                a = by_id.get(identifier)
                require(a and a["stage"] == "qualified" and a["bootId"] == window["bootId"]
                        and a["claim"] == job["claim"] and a["reservation"] == job["job"]
                        and job["firstInferenceStartNs"] <= unsigned(a["startNs"])
                        <= unsigned(a["ticketNs"]) < row["nativeReadCompletedNs"],
                        "missing or late winning Ticket")

    require(summary["bothSettled"] is True and row["settledClaims"] == 2 and not row["additionalClaims"]
            and row["workerStartBlock"] == summary["workerStartBlock"] == report["workerStartBlock"]
            and row["awardReview"] == {k: report[k] for k in ("outcome", "peers", "evidence")}
            and row["peerIds"] == sorted(p["node"] for p in report["peers"])
            and len(row["nativeReadings"]) == 1, "different reward series or award review")
    native = row["nativeReadings"][0]
    q = native["quote"]
    require(q["seriesAuthorityPresent"] is True and q["profileChecked"] is True
            and hash64(q["seriesManifest"]) == native["series"] == start["seriesJournalDigest"]
            and q["genesis"] == cp["genesis"] == completed["genesis"] and q["sink"] == cp["block"]
            and q["stateRoot"] == cp["palwCommitment"] and q["stateParent"] == cp["parent"]
            and q["innerStateRoot"] == cp["parentStateRoot"], "changed reward checkpoint")
    parent_daa = checked_parent_daa(cp, q)
    claims = {c["claim"]: c for c in q["claims"]}
    model = report["evidence"]["first"]["model"]
    require(model == start["model"], "different settlement model")
    seen = {}
    require(len(q["seriesJobs"]) == len(claims) == len(q["claims"]) == 2, "incomplete reward receipts")
    # Only the fixed, launch-pinned series can authorize a shared carrier.
    # Don't open an arbitrary path from an archived report.
    individual = set(claims)
    if required is not None:
        path_to_series = control.SESSION / "miner-worker-preparation/paid-series.json"
        require(miners[0]["manifest"]["path"] == str(path_to_series)
                and path_to_series.resolve(strict=True) == path_to_series and path_to_series.is_file()
                and path_to_series.stat().st_size <= 4 << 20, "unexpected launch series")
        series = path_to_series.read_bytes()
        require(hashlib.sha256(series).hexdigest() == start["seriesSha256"]
                and journal_digest(series) == native["series"], "changed launch series")
        individual = individual_assignments(series, q["seriesJobs"])
    for i, key in enumerate(("first", "second")):
        award, job = report["evidence"][key], q["seriesJobs"][i]
        record_award(seen, award)
        require(type(job["index"]) is int and job["index"] == i and award["model"] == model and job["claim"] == award["claim"] in claims,
                "different paid job order")
        checked = compare_award(job, claims[job["claim"]], award, parent_daa, individual=job["claim"] in individual)
        require(checked["settled"] and checked == row["models"][model][i], "reward no longer settled")
    files = [marker, path, start_path, manifest_path]
    if required is not None:
        files.append(path_to_series)
    return "PAIR_RECEIPTS_MATCHED", files


def verify_role_history(available, session, read, profile):
    """Rebuild each ROLE V2 binding from the archived seat data and original terms."""
    import hashlib
    import struct
    from protected_claim_observation import hash64, unsigned

    setup = session / "initial-setup"
    first = read(setup / "proposal-draft.json")
    second = read(setup / "role-terms-draft.json")
    schedules = {
        "initial": (first["validFromDaa"], first["serviceUntilExclusive"],
                    first["evidenceUntilExclusive"], first["exposureSompi"]),
        "successor": (first["rounds"]["ROLE"]["releaseFromDaa"], second["service_until_exclusive"],
                      second["evidence_until_exclusive"], second["exposure_sompi"]),
    }
    assignments, lots = set(), set()
    activation = unsigned(profile["commonRoleReleaseV2"]["descriptor"]["activation_daa"])
    previous_start = 0
    for generation, schedule in schedules.items():
        start, service, deadline, amount = map(unsigned, schedule)
        identity = None
        last_blue, last_daa = -1, 0
        debits = [0] * 4
        for event in ("accepted", "before", "released"):
            sample = available[generation + "-" + event][1]
            state, cp = sample["role"], sample["fleet"]["checkpoint"]
            assignment = hash64(state["assignment"])
            accepted, parent = unsigned(state["acceptedDaa"]), unsigned(state["parentDaa"])
            terms = tuple(unsigned(state[k]) for k in
                          ("serviceUntilExclusive", "evidenceUntilExclusive", "exposureEachSompi"))
            require(terms == (service, deadline, amount) and amount > 0 and 0 < activation <= accepted
                    and start <= accepted < service <= deadline
                    and accepted <= parent <= unsigned(cp["daa"]) and last_daa <= parent
                    and unsigned(cp["blue"]) > last_blue and state["liveLegacyAssignments"] == [],
                    "ROLE dates, terms or checkpoint order changed")
            last_blue, last_daa = cp["blue"], cp["daa"]
            seats = state["seats"]
            require([unsigned(s["seat"]) for s in seats] == list(range(4)), "invalid ROLE seats")
            indices = [unsigned(s["lot"]) for s in seats]
            bonds = [(hash64(s["bondTx"]), unsigned(s["output"], 32)) for s in seats]
            owners = [hash64(s["operator"]) for s in seats]
            require(all(indices) and len(set(owners)) == len(set(bonds)) == 4, "invalid ROLE lots or owners")
            version = struct.pack("<5Q", accepted, *indices)
            duty = b"".join(bytes.fromhex(owner + tx) + struct.pack("<I", output)
                            for owner, (tx, output) in zip(owners, bonds)) + struct.pack("<3Q", *terms)
            binding = hashlib.sha3_512(b"MISAKA/TB1/common-service-release/v2" + bytes.fromhex(assignment)
                                       + version + duty).hexdigest()
            current = (assignment, hash64(state["acceptedBlock"]), binding)
            require(binding == state["binding"] and identity in (None, current), "ROLE binding changed")
            identity = current
            if event == "accepted":
                keys = set(zip(bonds, indices))
                require(assignment not in assignments and lots.isdisjoint(keys) and accepted > previous_start
                        and parent == accepted and cp["parent"] == current[1], "reused or misplaced ROLE generation")
                assignments.add(assignment)
                lots.update(keys)
                previous_start = accepted
            elif event == "before":
                require(parent < deadline <= cp["daa"], "missing ROLE boundary")
            else:
                require(parent >= deadline, "early ROLE release")
            held = event != "released"
            for seat in seats:
                debit = unsigned(seat["courtDebitSompi"])
                require(debits[seat["seat"]] <= debit <= amount, "ROLE Court debit reverted or exceeded exposure")
                debits[seat["seat"]] = debit
                residual = amount - debit
                require(seat["held"] is held and (held or seat["openCases"] == [])
                        and unsigned(seat["heldSompi"]) == (residual if held else 0)
                        and unsigned(seat["releasedSompi"]) == (0 if held else residual),
                        "ROLE held or released balance changed")


def check_follower_group(stage, signed, award):
    """Match native carrier identity and signature presence. Consensus verifies the signatures."""
    import hashlib
    from testnet12_dag_parallel import check_final_group, execution_reference, rows

    txs = rows(signed["transactions"], 3)
    require(len(txs) in ((2, 3) if stage == "replay" else (3,)), "wrong signed group size")
    for tx in txs:
        require(tx["subnetworkId"] == "4b" + "00"*19 and tx["inputs"], "missing signed carrier")
        for value in [tx["payload"], *(i["signatureScript"] for i in tx["inputs"])]:
            require(isinstance(value, str) and value and bytes.fromhex(value).hex() == value, "missing carrier bytes")
    attempt = award["containerAttempt"] if "canonicalAttempt" in award else award["attempt"]
    claim = dict(claim=award["claim"], containerAttempt=attempt, executionAnchor=award["execClose"])
    origin = dict(execSlot=str(award["slot"]), reservation=award["reservation"])
    if stage == "final":
        check_final_group(txs, claim, origin)
        return
    reference = execution_reference(claim, origin)
    first, second = (tx["payload"] for tx in txs[:2])
    if stage == "replay":
        reply = bytes.fromhex(first)
        require(second == reference and reply.startswith(b"TB1RPL01") and len(reply) == 8 + 2592 + 4627
                and hashlib.sha3_512(b"MISAKA/private/TB1/PANEL/actor/v1" + reply[8:8+2592]).hexdigest() == award["actor"],
                "G14 signer or execution reference differs")
    else:
        # The award carries the signed registration context after the common V1 fields.
        prefix = b"MOE2REF2".hex() + reference[16:]
        disclosure = txs[2]["payload"]
        require(first == b"MOE3PAY1".hex() and second.startswith(prefix) and len(second) > len(prefix)
                and disclosure.startswith(b"TB1QFW01".hex()) and len(disclosure) > 16,
                "award packet differs from execution reference")


def stopped_followers(session, workers, stages, manifest_digest, evidence):
    """Reconstruct the selected six receipts from stopped workers, without accepting substitutes."""
    import hashlib
    import json
    from pathlib import Path
    from testnet12_dag_parallel import digest, distinct, number, rows

    inputs = {}

    def read(path, limit=4 << 20, *, stdout=False):
        require(path.is_file() and path.resolve(strict=True) == path, "missing or indirect follower evidence")
        with path.open("rb") as stream:
            raw = stream.read(limit + 1)
        require(0 < len(raw) <= limit, "empty or oversized follower evidence")
        inputs[str(path)] = hashlib.sha256(raw).hexdigest()
        if stdout:
            # The live collector considers only the final line of the last 16 KiB.
            raw = raw[-16384:].splitlines()[-1]
        result = json.loads(raw, object_pairs_hook=distinct)
        require(isinstance(result, dict), "invalid follower record")
        return result

    path = workers / "manifest.json"
    manifest = read(path)
    require(inputs[str(path)] == manifest_digest, "worker manifest changed after miner review")
    roster = rows(manifest["workers"], 256)
    binary = manifest["workerBinary"]
    seen, pids = set(), set()
    fields = ("outcome", "claim", "originalBlock", "approvalBlock", "actor", "finalMarker", "finalDaa",
              "awardBlock", "sourceBlock", "reservation", "work", "execClose", "stateRoot", "sink")
    for slot, row in enumerate(stages["claims"]):
        directory = session / "panel-worker-preparation" / f"job-{slot + 1}"
        for stage in ("replay", "final", "award"):
            receipt = row["receipts"][stage]
            i = number(receipt["workerIndex"], 1)
            require(i < len(roster) and i not in seen and roster[i]["command"] == "follow-paid-claim",
                    "wrong or reused follower")
            seen.add(i)
            worker = roster[i]
            start = read(workers / f"worker-{i}-started.json")
            pid = number(start["pid"], 1)
            require(pid not in pids and number(start["index"]) == i and start["timingConfig"] is None
                    and start["sourceCommit"] == manifest["sourceCommit"]
                    and start["binarySha256"] == binary["sha256"] and start["executable"] == binary["path"],
                    "follower start differs from launch")
            pids.add(pid)
            actor = digest(receipt["actor"]) if stage == "replay" else None
            stem = f"replay-{actor}" if actor else stage
            request = directory / (stem + "-request.json")
            packet = directory / (stem + "-paid.json")
            require(worker["request"]["path"] == str(request) and worker["outputPacket"] == str(packet),
                    "follower files belong to another job or actor")
            grant = read(request)
            op = grant["operation"]
            require(inputs[str(request)] == worker["request"]["sha256"] and number(grant["slot"]) == slot
                    and op["stage"] == stage and (not actor or op["replay_directory"] == str(directory / stem)),
                    "follower authorization differs from selected stage")
            stdout = workers / f"worker-{i}.stdout"
            terminal = read(stdout, 16 << 20, stdout=True)
            require((stage != "award" or "slot" in terminal) and number(terminal.get("slot", slot)) == slot,
                    "wrong native follower slot")
            digest(terminal["sink"])
            digest(terminal["stateRoot"])
            reconstructed = {key: terminal[key] for key in fields if key in terminal}
            reconstructed.update(workerIndex=i, stage=stage, slot=slot, workerActor=actor,
                                 stdoutSha256=inputs[str(stdout)], packetPresent=packet.exists())
            if reconstructed["packetPresent"]:
                signed = read(packet, 16 << 20)
                reconstructed["packetSha256"] = inputs[str(packet)]
                require(signed["genesis"] == manifest["genesis"], "wrong signed follower genesis")
                check_follower_group(stage, signed, evidence[("first", "second")[slot]])
                if stage in ("replay", "final"):
                    terms = signed["g14_approval" if actor else "public_final"]
                    require(terms["claim"] == row["claim"] and number(terms["deadlineExclusive"], 1)
                            and digest(terms["marker"]) and (actor or terms["marker"] == receipt["finalMarker"]),
                            "wrong signed claim or Final marker")
            else:
                require(not actor and not packet.is_symlink(), "missing or indirect follower packet")
            require(json.dumps(reconstructed, sort_keys=True) == json.dumps(receipt, sort_keys=True),
                    "selected receipt differs from original follower output")
    require(len(seen) == 6, "incomplete selected follower set")
    return inputs


def require_uninterrupted(session):
    # A late STOP can race the controller's last safety poll. Even a
    # dangling symlink is an intervention. Propagate other filesystem errors.
    try:
        (session / "STOP").lstat()
    except FileNotFoundError:
        return
    raise ValueError("STOP excludes unattended session credit")


def assess(control):
    require_uninterrupted(control.SESSION)
    profile, runtime = control.closure()
    available, missing = control.snapshots(profile)
    completed = control.read(runtime / "completed.json")
    workers = runtime / "ordinary-workers"
    files = [workers / name for name in ("award-report.json", "claim-stage-evidence.json", "cadence-verdict.json")]
    for name, path in (("awardReport", files[0]), ("obligations", runtime / "retained-obligations.json")):
        require(completed[name] == dict(path=str(path), sha256=control.digest(path)), "completion artifact changed")
    # The stopped log must reproduce both the award-time prefix and the
    # final observation. replay_pair also recovers missing legacy EXEC IDs.
    from testnet12_dag_miner import stopped_miners

    replay = stopped_miners(workers)
    require("replayedPair" in replay and replay["inputs"]["award-report.json"] == completed["awardReport"]["sha256"],
            "missing or changed award replay")
    pinned = {str(workers / name): sha for name, sha in replay["inputs"].items()}
    pinned[str(files[1])] = control.digest(files[1])
    report, stages, cadence = (control.read(path) for path in files)
    pair = paired_evidence(profile["genesis"], control.COMMIT, completed, report, stages, cadence)
    settlement, receipts = stopped_settlements(control, workers, completed, report, attempts=replay["attempts"])
    files.extend(receipts)
    files.extend(workers / name for name in replay["inputs"])
    if getattr(control, "REQUIRED_WORKER_WINDOW", None) is not None or "workerWindow" in report.get("timingProfile", {}):
        from pathlib import Path
        followers = stopped_followers(control.SESSION, workers, stages, replay["inputs"]["manifest.json"],
                                      report["evidence"])
        files.extend(map(Path, followers))
        pinned.update(followers)
    summary = control.SESSION / "review/role-observer/summary.json"
    files.extend([summary, runtime / "completed.json", *(path for path, _ in available.values())])
    full = not missing and len(available) == 6 and control.read(summary)["status"] == "TWO_GENERATIONS_OBSERVED"
    inputs = {str(path): control.digest(path) for path in dict.fromkeys(files)}
    require(all(inputs[path] == expected for path, expected in pinned.items()), "stopped worker evidence changed")
    require_uninterrupted(control.SESSION)
    return dict(verified=bool(full and pair["recordedAcceptancePassed"]), genesis=profile["genesis"], sourceCommit=control.COMMIT,
                scope="ISOLATED_PAIR_AND_LIVE_ROLE_ONLY", settlement=settlement, pair=pair, observedRole=full, missing=missing,
                restartIBD="UNVERIFIED", reorg="SEPARATE_EVIDENCE_REQUIRED", publicQualification=False,
                inputs=inputs)
