"""Locate the selected child committing a paid Final. A hint for the native verifier only."""
import re
import struct
import time

from paid_devnet_resume import read_committed_court_rows
from palw_fleet_pin import identity, selected
from protected_claim_observation import hash64, require, unsigned
from t12_paid_replay import journal_pin, read_journal

FINAL = struct.Struct("<64s64s64s64s64sI64sQ")
PREFIX = b"FOW1G14F"


def worker_files(producer_dir, panel_dir, registration, reservation, slot):
    """Read the normal CLI's atomically published first-Job journals, without choosing among attempts."""
    for directory in (producer_dir, panel_dir):
        require(directory.is_dir() and not directory.is_symlink(), "worker directory missing or linked")
    require(not producer_dir.samefile(panel_dir), "shared worker directory")
    paths = list(producer_dir.glob("original-*.jsonl"))
    require(len(paths) <= 1, "ambiguous producer journal")
    if not paths:
        return None
    producer = paths[0]
    claim = hash64(producer.stem.removeprefix("original-"))
    panel = panel_dir / f"panel-{claim}.jsonl"
    if not panel.exists() and not panel.is_symlink():
        return None
    evidence = dict(producer=journal_pin(producer), replay=journal_pin(panel),
                    registration=registration, reservation=reservation, slot=slot)
    require(journal_target(evidence)[0] == claim, "worker journal name differs from Claim")
    return evidence


def journal_target(evidence):
    producer = read_journal(*evidence["producer"])
    replay = read_journal(*evidence["replay"])
    attempt = producer[0]["attempt"]
    claim = hash64(producer[-1]["claim"])
    require(re.fullmatch("[0-9a-f]{64}", attempt) and replay[0]["attempt"] == attempt
            and claim == replay[0]["claim"] == replay[-1]["claim"]
            and unsigned(producer[0]["slot"]) == unsigned(evidence["slot"]), "different worker targets")
    if "selectedBinding" in evidence:
        for key in ("assignment", "authority", "genesis"):
            hash64(evidence["selectedBinding"][key])
        hash64(evidence["decision"])
    else:
        hash64(evidence["registration"])
        hash64(evidence["reservation"])
    return claim, attempt


def receipt_at(peer, child, claim):
    rows = read_committed_court_rows(peer, dict(child, parentStateRoot=child["palwCommitment"]))
    matches = []
    for key, value in rows.items():
        if key.startswith(PREFIX):
            require(len(key) == 72 and len(value) == FINAL.size, "malformed Final record")
            if value[:64] == claim:
                matches.append((hash64(key[8:].hex()), value))
    require(len(matches) <= 1, "ambiguous Final markers")
    return matches[0] if matches else None


def locate(peer, tip, claim, *, limit=4096, check=lambda: None):
    """Follow selected parents. Equal DAA scores alone do not identify the carrying block."""
    key = bytes.fromhex(hash64(claim))
    head = child = selected(peer, hash64(tip))
    record = receipt_at(peer, head, key)
    if record is None:
        return None
    marker, raw = record
    daa = FINAL.unpack(raw)[-1]
    for _ in range(unsigned(limit)):
        check()
        parent = selected(peer, child["parent"])
        require(parent["blue"] < child["blue"] and daa <= parent["daa"] <= child["daa"],
                "inconsistent Final ancestry")
        if parent["daa"] == daa:
            if child != head:
                require(receipt_at(peer, child, key) == record, "Final record missing or changed")
            previous = receipt_at(peer, parent, key)
            if previous is None:
                require(selected(peer, tip) == head and selected(peer, child["block"]) == child,
                        "Final selection changed")
                return dict(child=child["block"], marker=marker)
            require(previous == record, "Final record differs along selected branch")
        child = parent
    raise ValueError("Final exceeds selected history search bound")


def discover(peers, evidence, network, genesis, *, until, watch=lambda: None):
    """Wait only within the controller's existing monotonic observation window."""
    def check():
        watch()
        require(time.monotonic() < until, "Final observation timed out")

    check()
    claim, attempt = journal_target(evidence)
    require(len(peers) == 4, "need four observers")
    fleet = [identity(peer) for peer in peers]
    require(len({row["peer"] for row in fleet}) == 4 and all(
        (r["genesis"], r["params"], r["schedule"]) == (genesis, fleet[0]["params"], fleet[0]["schedule"])
        for r in fleet), "different Final observer profiles or duplicate peers")
    last = None
    while True:
        check()
        heads = [peer.call("getBlockDagInfo") for peer in peers]
        require(all(row["network"] == network for row in heads), "wrong observation network")
        tips = {hash64(row["sink"]) for row in heads}
        if len(tips) == 1 and last not in tips:
            last = tips.pop()
            found = locate(peers[0], last, claim, check=check)
            if found:
                require([identity(peer) for peer in peers] == fleet, "Final observers changed")
                check()
                return dict(found, claim=claim, attempt=attempt, identities=fleet)
        time.sleep(min(1, max(0, until - time.monotonic())))
