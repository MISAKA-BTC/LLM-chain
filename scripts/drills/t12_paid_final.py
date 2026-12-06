"""Verify a winner-only paid Final from four synced testnet-12 nodes. Read-only.

Supply the selected child immediately following the Final block. Use one local
wRPC tunnel per node and a tb1-ready-fixture supporting the deployed override profile. The output directory
must be new. report.json is written only after all selected-chain checks pass.
"""
import argparse
from contextlib import ExitStack, closing
import json
from pathlib import Path
import re
import subprocess
import sys

from misaka_wrpc_json import WsRpc
from palw_devnet_spent import pinned_carriage
from palw_fleet_pin import observe
from protected_claim_observation import block_read, hash64, require
from protected_registration_workflow import write_new
from tb1_recovery_request import GENESIS


sys.path.append(str(Path(__file__).resolve().parents[2] / "misaka/palw/tir/lower/tools"))
from check_decoder_work import work_ticket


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


def collect(peers, child, claim, marker, attempt, fixture, directory, profile=None):
    for value in (child, claim, marker):
        hash64(value)
    require(re.fullmatch("[0-9a-f]{64}", attempt), "invalid EXEC attempt")
    before = observe(peers, child)
    checkpoint = before["checkpoint"]
    require(checkpoint["genesis"] == GENESIS, "wrong genesis")
    for peer in peers:
        require(peer.call("getBlockDagInfo")["network"] == "testnet-12", "wrong network")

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
    command = [str(fixture.resolve(strict=True)), "--read-t12-hex64-final", str(profile.resolve(strict=True)) if profile else "-", "testnet-12", str(carriage_path),
               carriage["parent"], carriage["root"], checkpoint["palwCommitment"], claim, marker, attempt,
               str(final_block), str(committing_child)]
    receipt = json.loads(subprocess.check_output(command))
    require(receipt["claim"] == claim and receipt["finalMarker"] == marker
            and receipt["finalBlock"] == carriage["parent"], "unexpected public Final")
    def check_checkpoint(report):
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
    if verified["court"] == "PostFinalNotice":
        terms = verified.get("postFinal", {})
        require(all(type(terms.get(k)) is int and terms[k] > 0 for k in
                    ("noticeUntilDaa", "noticeWidthDaa", "minerLiabilitySompi", "panelLiabilitySompi"))
                and type(verified.get("finalDaa")) is int
                and verified["finalDaa"] + terms["noticeWidthDaa"] == terms["noticeUntilDaa"],
                "missing or inconsistent post-Final notice and liability evidence")
    require(verified.get("g14Approval", {}).get("block") == receipt["approvalBlock"],
            "authenticated G14 approval body missing")
    g14 = verified["g14Approval"]
    actor = hash64(g14["actor"])
    require(actor == verified["actor"] and actor not in (hash64(g14["producerActor"]), hash64(g14["executorActor"])),
            "G14 signer is not an independent selected seat")
    winner = verified["winner"]
    snapshot = hash64(winner.get("difficultySnapshot", ""))
    require(int(snapshot, 16) != 0, "missing EXEC difficulty snapshot")
    close_daa = winner.get("closeDaa")
    require(type(close_daa) is int and close_daa >= 0
            and close_daa == headers[close]["daaScore"],
            "winner target refers to a different EXEC close DAA")
    verify_winner(winner, attempt)
    tb1 = verified["tb1"]
    exec_cert = save_block("exec-certificate", hash64(tb1["execCertificate"]), False)
    panel_close = save_block("panel-close", hash64(tb1["panelClose"]), False)
    panel_cert = save_block("panel-certificate", hash64(tb1["panelCertificate"]), False)
    path = [close, exec_cert, original, panel_close, panel_cert, approval, final_block, committing_child]
    blue = [headers[file]["blueScore"] for file in path]
    require(all(type(n) is int and 0 <= n < 2**64 for n in blue) and all(a < b for a, b in zip(blue, blue[1:])),
            "TB1 publications and Final evidence are out of selected-chain order")
    after = observe(peers, child)
    require(after["checkpoint"] == checkpoint, "Final checkpoint moved during collection")
    for prior, current in zip(before["nodes"], after["nodes"]):
        require(all(prior[key] == current[key] for key in ("peer", "importEpoch")), "peer changed during collection")
    result = dict(fleet=after, carriage=carriage, final=verified)
    write_new(directory / "report.json", result)
    return result


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--ports", type=int, nargs=4, required=True)
    p.add_argument("--profile", required=True, type=Path, help="Exact override JSON used by the four candidate nodes")
    p.add_argument("--fixture", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    for name in ("child", "claim", "marker", "attempt"):
        p.add_argument("--" + name, required=True)
    args = p.parse_args()
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc(port=port, timeout=90))) for port in args.ports]
        print(json.dumps(collect(peers, args.child, args.claim, args.marker, args.attempt, args.fixture, args.output, args.profile), indent=2))
