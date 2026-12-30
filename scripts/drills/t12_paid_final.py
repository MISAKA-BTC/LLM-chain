"""Verify a winner-only paid Final from four synced testnet-12 or isolated paid nodes. Read-only.

Supply the selected child immediately following the Final block or use
--discover-seconds with both sealed worker journals for automatic discovery. Use one local
wRPC tunnel per node and a tb1-ready-fixture built for the deployed consensus
profile. Both Final reads must echo the supplied public profile digest and match
the four nodes. Omit --profile for the compiled testnet-12 parameters. The output directory
must be new. report.json is written only after all selected-chain checks pass.
For the first public SmolLM2 run provide both independently pinned journals
and the expected registration, reservation and slot. Otherwise the report is
a chain observation only and carries no workerReplay result.
For ordinary Devnet use --devnet-launch with the fixed paid_autonomous_four
manifest. A BFT outage requires the separate custody monitor in tb1_outage_final.
"""
import argparse
from hashlib import sha256
from contextlib import ExitStack, closing
import json
import os
import stat
from pathlib import Path
import re
import subprocess
import sys
import time

from misaka_wrpc_json import WsRpc
from palw_devnet_spent import pinned_carriage
from palw_fleet_pin import observe
from protected_claim_observation import block_read, hash64, require, unsigned
from protected_registration_workflow import write_new
from tb1_recovery_request import GENESIS


sys.path.append(str(Path(__file__).resolve().parents[2] / "misaka/palw/tir/lower/tools"))
from check_decoder_work import work_ticket


def public_profile_bytes(path):
    # Apply the same regular-file and size bounds before copying or hashing
    # the profile as the native reader applies when decoding it.
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW), "rb") as stream:
        require(stat.S_ISREG(os.fstat(stream.fileno()).st_mode), "expected a regular public profile")
        data = stream.read((4 << 20) + 1)
    require(0 < len(data) <= 4 << 20, "invalid public profile size")
    return data


def verify_winner(winner, attempt):
    counts, roots = winner["counts"], winner["roots"]
    require(len(counts) == len(roots) == 4 and all(type(n) is int and 0 < n < 2**64 for n in counts)
            and counts[0] + counts[1] == counts[3], "invalid HEX64 tree counts")
    def digest(text):
        require(isinstance(text, str) and re.fullmatch("[0-9a-f]{128}", text), "invalid HEX64 commitment")
        return bytes.fromhex(text)

    ticket = work_ticket(digest(winner["descriptor"]), bytes.fromhex(attempt),
                         [(n, digest(root)) for n, root in zip(counts, roots)])
    require(ticket.hex() == winner["ticket"], "Original Ticket differs from its four roots")
    target = winner["target"]
    require(isinstance(target, str) and re.fullmatch("[0-9a-f]{66}", target)
            and int.from_bytes(ticket, "big") < int(target, 16) <= 2**256,
            "Original Ticket misses the frozen EXEC target")


def collect(peers, child, claim, marker, attempt, fixture, directory, profile=None, *, worker_evidence=None):
    return _collect(peers, child, claim, marker, attempt, fixture, directory, profile, None, worker_evidence=worker_evidence)


def discovery_seconds(seconds, *, isolated, automatic):
    # Read-only observers inherit the session's remaining time from their
    # supervisor. They cannot authorize operation, resume, or reset its clock.
    from devnet_verification import RUN_SECONDS
    limit = RUN_SECONDS if isolated and automatic else 7200
    require(type(seconds) is int and 0 < seconds <= limit, "outside Final observation window")
    return seconds


def ordinary_profile(launch):
    from paid_autonomous_four import (generation_pin, check_generation_argv, observation_indices,
                                      check_falcon_argv, check_role_release_argv, role_release_pin, sha256_file)
    from tb1_common_recovery_request import check_role_release_order
    from paid_model_admission_fleet import observer_ports
    from t12_paid_profiles import fleet_pin, pinned_json
    launch_pin = dict(path=str(launch), sha256=sha256_file(launch))
    plan = pinned_json(launch_pin)
    topology = pinned_json(plan["topology"])
    network, wire, digest, economics = topology["profile"]
    require(network == "devnet-1" and hash64(plan["genesis"]) != GENESIS
            and digest == plan["manifestSha256"] == sha256_file(wire)
            and plan["releaseProfileSha256"] == sha256_file(economics), "wrong paid Devnet manifest")
    require(not any(d.get("paidFalcon") is not None for d in (plan, topology)),
            "Final reader does not support Falcon")
    require(plan.get("roleReleaseV2") == topology.get("roleReleaseV2"), "different ROLE release pins")
    require(plan.get("tb1Generation") == topology.get("tb1Generation"), "different generation pins")
    from paid_direct_profile import direct_profile
    direct = direct_profile(plan, topology)
    role_flags, role = role_release_pin(plan.get("roleReleaseV2"), plan["genesis"])
    flags, generation = generation_pin(plan.get("tb1Generation"), plan["genesis"])
    if generation is not None:
        check_role_release_order(generation["rules"], role)
    for node in topology["node"]:
        check_falcon_argv(node["argv"], [])
        check_role_release_argv(node["argv"], role_flags)
        check_generation_argv(node["argv"], flags, direct=direct)
    nodes = topology["node"]
    ports = observer_ports([nodes[i] for i in observation_indices(plan, len(nodes))])
    ordinary = role_flags or flags or plan.get("firstPaidFinal", {}).get("selectedSeries") is True
    options = ["--ordinary-paid-final", *(direct.reader if direct else ()), *role_flags, *flags] if ordinary else []
    isolated = dict(genesis=plan["genesis"], params=plan["consensusParamsId"], schedule=plan["consensusScheduleId"],
                    args=[wire, digest, economics, *options], ordinary=True)
    if "longRunLimits" in plan or "fleetRegistry" in plan:
        require("fleetRegistry" in plan and len(nodes) == 8, "expected eight-node paid registry")
        isolated.update(launchPin=launch_pin, fleetPin=fleet_pin(plan))
    return isolated, ports


def selected_fleet(peers, isolated, before):
    # The admission RPC can only open the current selected tip. It cannot
    # supply a missing historical decision. The certified EXEC receipt must
    # independently name the same decision and decoder when replayed.
    from paid_autonomous_four import confirm_decisions
    from t12_paid_profiles import pinned_json
    from t12_paid_replay import isolated_fleet
    tips = {hash64(peer.call("getBlockDagInfo")["sink"]) for peer in peers}
    require(len(peers) == 4 and len(tips) == 1, "different paid admission tips")
    tip, = tips
    admission = confirm_decisions(peers, tip, isolated["fleetPin"])
    require(admission["point"]["block"] == tip, "different paid admission checkpoint")
    for node, prior in zip(admission["nodes"], before["nodes"], strict=True):
        require(node["peer"] == prior["peer"] and unsigned(node["importEpoch"]) == unsigned(prior["importEpoch"])
                and node["sink"] == tip, "peer or import changed during paid admission")
    profiles = isolated_fleet(pinned_json(isolated["launchPin"]), admission,
                              expected_digest=isolated["fleetPin"]["profileSha256"])
    return profiles, tip


def collect_discovered(peers, evidence, fixture, directory, *, until, profile=None, isolated=None, watch=lambda: None, check_pins=lambda: None):
    from t12_final_discovery import discover
    network, genesis = ("testnet-12", GENESIS) if isolated is None else ("devnet-1", hash64(isolated["genesis"]))
    target = discover(peers, evidence, network, genesis, until=until, watch=watch)
    check_pins()
    return _collect(peers, **target, fixture=fixture, directory=directory, profile=profile,
                    isolated=isolated, worker_evidence=evidence, until=until, watch=watch, check_pins=check_pins)


def _collect(peers, child, claim, marker, attempt, fixture, directory, profile, isolated, *,
             worker_evidence=None, identities=None, until=None, watch=lambda: None, check_pins=lambda: None):
    network, genesis, extra = ("testnet-12", GENESIS, [])
    if isolated is not None:
        network, genesis, extra = "devnet-1", hash64(isolated["genesis"]), isolated["args"]
        require(genesis != GENESIS and profile is None, "incompatible isolated profile")
    ordinary = isolated is not None and isolated.get("ordinary") is True
    outage = isolated is not None and not ordinary
    for value in (child, claim, marker):
        hash64(value)
    require(re.fullmatch("[0-9a-f]{64}", attempt), "invalid EXEC attempt")
    profile = profile.parent.resolve(strict=True) / profile.name if profile is not None else None
    expected_profile = sha256(public_profile_bytes(profile)).hexdigest() if profile else None
    before = observe(peers, child, include_parent_daa=True, include_selected_daa=True)
    if identities is not None:
        for prior, node in zip(identities, before["nodes"], strict=True):
            require(all(node[k] == v for k, v in prior.items()), "observer changed since discovery")
    checkpoint = before["checkpoint"]
    require(checkpoint["genesis"] == genesis, "wrong genesis")
    if ordinary:
        require(identities is not None and worker_evidence is not None and
                all(checkpoint[k] == isolated[k] for k in ("params", "schedule")), "different isolated launch")
    for peer in peers:
        require(peer.call("getBlockDagInfo")["network"] == network, "wrong network")

    directory.mkdir(parents=True, exist_ok=False)
    carriage_path = directory / "final-state.borsh"
    with carriage_path.open("xb") as out:
        carriage = pinned_carriage(peers[0], child, out)
    require((carriage["parent"], carriage["root"]) == (checkpoint["parent"], checkpoint["parentStateRoot"]),
            "carriage differs from the agreed checkpoint")
    for peer in peers[1:]:
        require(pinned_carriage(peer, child) == carriage, "Final state carriage differs across nodes")

    headers = {}

    def save_block(name, block, transactions=True):
        path = directory / (name + ".json")
        body = block_read(peers[0], block, transactions)
        require(body["verboseData"]["isChainBlock"] is True, "evidence block is outside selected chain")
        headers[path] = body["header"]
        write_new(path, body)
        return path

    final_block = save_block("final", carriage["parent"])
    committing_child = save_block("committing-child", child, False)
    command = [str(fixture.resolve(strict=True)), "--read-t12-hex64-final", str(profile) if profile else "-", network, str(carriage_path),
               carriage["parent"], carriage["root"], *extra, checkpoint["palwCommitment"], claim, marker, attempt,
               str(final_block), str(committing_child)]
    receipt = json.loads(subprocess.check_output(command))
    require(receipt["claim"] == claim and receipt["finalMarker"] == marker
            and receipt["finalBlock"] == carriage["parent"], "unexpected public Final")
    def check_checkpoint(report):
        if ordinary and "--ordinary-paid-final" in extra:
            require(report.get("ordinaryPaidFinal") is True and "restart" not in report,
                    "Final reader did not confirm ordinary paid Devnet scope")
        require(report.get("profileSha256") == expected_profile, "Final reader did not confirm the requested profile bytes")
        require(all(report.get(key) == checkpoint[key] for key in ("genesis", "params", "schedule")),
                "Final reader consensus profile differs from the four nodes")
        require(report.get("committingChild") == child and report.get("committedRoot") == checkpoint["palwCommitment"]
                and report.get("point") == checkpoint["parent"], "Final reader opened a different checkpoint")

    check_checkpoint(receipt)
    original = save_block("original", hash64(receipt["originalBlock"]))
    close = save_block("exec-close", hash64(receipt["close"]))
    approval = save_block("g14-approval", hash64(receipt["approvalBlock"]))
    verified = json.loads(subprocess.check_output(command + [str(original), str(close), str(approval)]))
    check_checkpoint(verified)
    require(all(verified.get(k) == v for k, v in receipt.items()), "Final receipt changed while opening evidence")
    require(verified.get("winner") and verified["attempt"] == attempt and verified["court"] in ("PostFinalNotice", "ReplayVerified"),
            "winner-only Final and G14 evidence missing")
    final_daa = unsigned(verified.get("finalDaa"))
    require(final_daa == unsigned(verified.get("daa")) == checkpoint["parentDaa"]
            == unsigned(headers[final_block]["daaScore"]),
            "Final DAA differs from the four-node selected parent")
    deadline = unsigned(verified.get("deadline"))
    if verified["court"] == "PostFinalNotice":
        terms = verified.get("postFinal", {})
        require(all(type(terms.get(k)) is int and terms[k] > 0 for k in
                    ("noticeUntilDaa", "noticeWidthDaa", "minerLiabilitySompi", "panelLiabilitySompi"))
                and final_daa + terms["noticeWidthDaa"] == terms["noticeUntilDaa"] < 2**64,
                "missing or inconsistent post-Final notice and liability evidence")
    else:
        require(final_daa >= deadline and "postFinal" not in verified,
                "ReplayVerified Final conflicts with the original Court contract")
    require(verified.get("g14Approval", {}).get("block") == receipt["approvalBlock"],
            "authenticated G14 approval body missing")
    g14 = verified["g14Approval"]
    require(hash64(verified.get("duty")) == g14.get("duty"), "G14 approval differs from the Final duty")
    approval_daa = unsigned(g14.get("daa"))
    require(approval_daa == unsigned(headers[approval]["daaScore"]) and approval_daa < deadline,
            "G14 approval DAA differs from the block or misses the original deadline")
    actor = hash64(g14["actor"])
    require(actor == verified["actor"] and actor not in (hash64(g14["producerActor"]), hash64(g14["executorActor"])),
            "G14 signer is not an independent selected seat")
    winner = verified["winner"]
    snapshot = hash64(winner.get("difficultySnapshot", ""))
    require(int(snapshot, 16) != 0, "missing EXEC difficulty snapshot")
    close_daa = unsigned(winner.get("closeDaa"))
    require(close_daa == unsigned(headers[close]["daaScore"]),
            "winner target refers to a different EXEC close DAA")
    original_daa = unsigned(winner.get("originalDaa"))
    require(original_daa == unsigned(headers[original]["daaScore"])
            and close_daa <= original_daa <= approval_daa <= final_daa,
            "Original, G14 and Final DAAs differ from selected history")
    verify_winner(winner, attempt)
    tb1 = verified["tb1"]
    exec_cert = save_block("exec-certificate", hash64(tb1["execCertificate"]), False)
    panel_close = save_block("panel-close", hash64(tb1["panelClose"]), False)
    panel_cert = save_block("panel-certificate", hash64(tb1["panelCertificate"]), False)
    path = [close, exec_cert, original, panel_close, panel_cert, approval, final_block, committing_child]
    if outage:
        restart = verified["restart"]
        certificate = save_block("restart-certificate", hash64(restart["certificate"]), False)
        start = save_block("restart", hash64(restart["start"]), False)
        ready = save_block("joint-ready", hash64(restart["ready"]), False)
        require(unsigned(restart["startDaa"]) == unsigned(headers[start]["daaScore"])
                and unsigned(restart["from"]) <= restart["startDaa"] < unsigned(restart["until"])
                and unsigned(restart["certifiedDaa"]) == unsigned(headers[certificate]["daaScore"])
                and restart["certifiedDaa"] < restart["startDaa"]
                and winner["model"] == isolated["model"], "wrong emergency window, receipt or model")
        path = [certificate, start, ready, *path]
    blue = [headers[file]["blueScore"] for file in path]
    require(all(type(n) is int and 0 <= n < 2**64 for n in blue) and all(a < b for a, b in zip(blue, blue[1:])),
            "TB1 publications and Final evidence are out of selected-chain order")
    if outage:
        require(unsigned(isolated["beforeBlue"]) < blue[1], "recovery predates BFT shutdown")

    replay_result = admission_tip = None
    if worker_evidence is not None:
        from t12_paid_replay import check_public, check_isolated
        if "selectedBinding" in worker_evidence:
            from tb1_selected_series import bind_receipt
            require(ordinary and verified.get("ordinaryPaidFinal") is True and identities is not None,
                    "selected series requires automatic ordinary Devnet observation")
            worker_evidence = bind_receipt(worker_evidence, verified)
        if isolated is None:
            replay_result = check_public(verified, worker_evidence)
        elif ordinary and "fleetPin" in isolated:
            profiles, admission_tip = selected_fleet(peers, isolated, before)
            replay_result = check_isolated(verified, worker_evidence, genesis, fleet=profiles)
        else:
            replay_result = check_isolated(verified, worker_evidence, genesis)

    def confirm():
        current = observe(peers, child, include_parent_daa=True, include_selected_daa=True)
        require(current["checkpoint"] == checkpoint, "Final checkpoint moved during collection")
        for prior, node in zip(before["nodes"], current["nodes"], strict=True):
            require(prior["peer"] == node["peer"]
                    and unsigned(prior["importEpoch"]) == unsigned(node["importEpoch"]),
                    "peer changed during collection")
        return current

    after = confirm()
    if isolated is None or identities is not None:
        # A common historical child can survive divergent heads. A move during
        # the read needs one more complete barrier on the same four imports.
        def tips(report):
            return {hash64(n["sink"]) for n in report["nodes"]}

        current = tips(after)
        require(len(current) == 1, "different selected tips on the fleet")
        if admission_tip is not None:
            require(current == {admission_tip}, "paid admission tip moved during replay")
        if tips(before) != current:
            after = confirm()
            require(tips(after) == current, "selected tip moved again during confirmation")
    check_pins()
    watch()
    require(until is None or time.monotonic() < until, "Final verification timed out")
    result = dict(fleet=after, carriage=carriage, final=verified)
    if replay_result is not None:
        result["workerReplay"] = replay_result
    if ordinary:
        result["scope"] = "isolated paid Final only"
    if isolated is None or ordinary:
        write_new(directory / "report.json", result)
    return result


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    source = p.add_mutually_exclusive_group(required=True)
    source.add_argument("--ports", type=int, nargs=4)
    source.add_argument("--devnet-launch", type=Path)
    p.add_argument("--worker-dirs", nargs=2, type=Path, metavar=("PRODUCER", "PANEL"))
    p.add_argument("--profile", type=Path,
                   help="Public testnet-12 override JSON. Omit for compiled parameters")
    p.add_argument("--fixture", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    for name in ("child", "claim", "marker", "attempt"):
        p.add_argument("--" + name)
    p.add_argument("--discover-seconds", type=int)
    p.add_argument("--fixture-sha256")
    p.add_argument("--launch-sha256")
    p.add_argument("--producer-journal", nargs=2, metavar=("PATH", "SHA256"))
    p.add_argument("--g14-journal", nargs=2, metavar=("PATH", "SHA256"))
    p.add_argument("--registration")
    p.add_argument("--reservation")
    p.add_argument("--slot", type=int)
    args = p.parse_args()
    evidence = dict(producer=args.producer_journal, replay=args.g14_journal,
                    registration=args.registration, reservation=args.reservation, slot=args.slot)
    isolated = None

    def check_pins():
        from rfc12_acceptance_observe import sha256_file
        if args.launch_sha256 is not None:
            require(args.devnet_launch and sha256_file(args.devnet_launch) == args.launch_sha256, "changed launch")
        if args.fixture_sha256 is not None:
            require(sha256_file(args.fixture) == args.fixture_sha256, "changed native reader")

    check_pins()
    if args.devnet_launch:
        if args.profile or not args.discover_seconds:
            p.error("use --devnet-launch only with automatic discovery and no public profile")
        isolated, args.ports = ordinary_profile(args.devnet_launch)
    if args.worker_dirs:
        if (not args.discover_seconds or args.producer_journal or args.g14_journal
                or not args.registration or not args.reservation or args.slot is None):
            p.error("directory discovery requires registration, reservation, slot and no manual journals")
        hash64(args.registration)
        hash64(args.reservation)
        unsigned(args.slot)
    elif all(v is None for v in evidence.values()):
        evidence = None
    elif any(v is None for v in evidence.values()):
        p.error("need both journals with digests and the expected registration, reservation and slot")
    ids = (args.child, args.claim, args.marker, args.attempt)
    if args.discover_seconds is not None:
        try:
            discovery_seconds(args.discover_seconds, isolated=isolated is not None, automatic=bool(args.worker_dirs))
        except ValueError as exc:
            p.error(str(exc))
        if any(x is not None for x in ids) or evidence is None:
            p.error("automatic discovery requires worker evidence and no manual IDs")
    elif not all(ids):
        p.error("supply child, claim, marker and attempt or use --discover-seconds")
    until = time.monotonic() + (args.discover_seconds or 0)
    if args.worker_dirs:
        from t12_final_discovery import worker_files
        while True:
            require(time.monotonic() < until, "worker observation timed out")
            evidence = worker_files(*args.worker_dirs, args.registration, args.reservation, args.slot)
            if evidence:
                break
            time.sleep(1)
    check_pins()
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc(port=port, timeout=90))) for port in args.ports]
        if args.discover_seconds:
            # Recheck the approved inputs after discovery and before writing the report.
            report = collect_discovered(peers, evidence, args.fixture, args.output, profile=args.profile,
                                        until=until, isolated=isolated, check_pins=check_pins)
        else:
            report = collect(peers, *ids, args.fixture, args.output, args.profile, worker_evidence=evidence)
        print(json.dumps(report, indent=2))
