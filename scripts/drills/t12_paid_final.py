"""Verify a winner-only paid Final from four synced testnet-12 nodes. Read-only.

Supply the selected child immediately following the Final block. Use one local
wRPC tunnel per node and a tb1-ready-fixture built for the deployed consensus
profile. Both Final reads must echo the supplied public profile digest and match
the four nodes. Omit --profile for the compiled testnet-12 parameters. The output directory
must be new. report.json is written only after all selected-chain checks pass.
For the first public SmolLM2 run provide both independently pinned journals
and the expected registration, reservation and slot. Otherwise the report is
a chain observation only and carries no workerReplay result.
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


def _collect(peers, child, claim, marker, attempt, fixture, directory, profile, isolated, *, worker_evidence=None):
    network, genesis, extra = ("testnet-12", GENESIS, [])
    if isolated is not None:
        network, genesis, extra = "devnet-1", hash64(isolated["genesis"]), isolated["args"]
        require(genesis != GENESIS and profile is None, "incompatible isolated profile")
    for value in (child, claim, marker):
        hash64(value)
    require(re.fullmatch("[0-9a-f]{64}", attempt), "invalid EXEC attempt")
    profile = profile.parent.resolve(strict=True) / profile.name if profile is not None else None
    expected_profile = sha256(public_profile_bytes(profile)).hexdigest() if profile else None
    before = observe(peers, child, include_parent_daa=True, include_selected_daa=True)
    checkpoint = before["checkpoint"]
    require(checkpoint["genesis"] == genesis, "wrong genesis")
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
    if isolated is not None:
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
    if isolated is not None:
        require(unsigned(isolated["beforeBlue"]) < blue[1], "recovery predates BFT shutdown")

    replay_result = None
    if worker_evidence is not None:
        require(isolated is None, "public worker evidence cannot be used for an outage drill")
        from t12_paid_replay import check_public
        replay_result = check_public(verified, worker_evidence)

    def confirm():
        current = observe(peers, child, include_parent_daa=True, include_selected_daa=True)
        require(current["checkpoint"] == checkpoint, "Final checkpoint moved during collection")
        for prior, node in zip(before["nodes"], current["nodes"], strict=True):
            require(prior["peer"] == node["peer"]
                    and unsigned(prior["importEpoch"]) == unsigned(node["importEpoch"]),
                    "peer changed during collection")
        return current

    after = confirm()
    if isolated is None:
        # A common historical child can survive divergent heads. A move during
        # the read needs one more complete barrier on the same four imports.
        def tips(report):
            return {hash64(n["sink"]) for n in report["nodes"]}

        current = tips(after)
        require(len(current) == 1, "different selected tips on the public fleet")
        if tips(before) != current:
            after = confirm()
            require(tips(after) == current, "public selected tip moved again during confirmation")
    result = dict(fleet=after, carriage=carriage, final=verified)
    if replay_result is not None:
        result["workerReplay"] = replay_result
    if isolated is None:
        write_new(directory / "report.json", result)
    return result


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--ports", type=int, nargs=4, required=True)
    p.add_argument("--profile", type=Path,
                   help="Public testnet-12 override JSON. Omit for compiled parameters")
    p.add_argument("--fixture", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    for name in ("child", "claim", "marker", "attempt"):
        p.add_argument("--" + name, required=True)
    p.add_argument("--producer-journal", nargs=2, metavar=("PATH", "SHA256"))
    p.add_argument("--g14-journal", nargs=2, metavar=("PATH", "SHA256"))
    p.add_argument("--registration")
    p.add_argument("--reservation")
    p.add_argument("--slot", type=int)
    args = p.parse_args()
    evidence = dict(producer=args.producer_journal, replay=args.g14_journal,
                    registration=args.registration, reservation=args.reservation, slot=args.slot)
    if all(v is None for v in evidence.values()):
        evidence = None
    elif any(v is None for v in evidence.values()):
        p.error("need both journals with digests and the expected registration, reservation and slot")
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc(port=port, timeout=90))) for port in args.ports]
        print(json.dumps(collect(peers, args.child, args.claim, args.marker, args.attempt, args.fixture, args.output, args.profile,
                                 worker_evidence=evidence), indent=2))
