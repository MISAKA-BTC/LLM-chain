"""Verify public Original receipts against a selected, quiescent archival branch.

A header opens the state of its selected parent. The first opening is the
state *before* the Original and the last is the state before the pinned sink.
Current views at the sink must be compared separately. No award, certification,
settlement or live qualification is inferred from receipt presence.
"""
from hashlib import blake2b, sha256
import struct

from paid_devnet_resume import read_committed_court_rows
from palw_fleet_pin import selected
from protected_claim_observation import hash64, require, unsigned
from testnet12_reopen import kernel_rows
from testnet12_reopen_claims import _parent_rows


def selected_path(rpc, tip, earliest, ids):
    """Walk every selected edge. Blue score can jump, DAA can repeat."""
    block = hash64(tip["block"])
    path = {}
    successor = None
    while True:
        head = selected(rpc, block)
        blue = unsigned(head["blue"])
        daa = unsigned(head["daa"])
        require(block not in path and blue >= earliest["blue"], "missing Original on selected branch")
        if successor is None:
            require(head == tip, "pinned tip changed")
        else:
            require(blue < successor["blue"] and daa <= successor["daa"], "inverted selected edge")
        root, rows = _parent_rows(rpc, head, "claims")
        require(not any(key in rows for key in ids), "Original also has a chain row")
        path[block] = (head, root)
        if head == earliest:
            return path
        successor, block = head, head["parent"]


def court_edge(rpc, path, head):
    """Verify both collections against the same header and the recorded path."""
    root, _ = _parent_rows(rpc, head, "claims")
    require(path.get(head["block"]) == (head, root), "event is off the selected path")
    return read_committed_court_rows(rpc, dict(head, parentStateRoot=head["palwCommitment"]))


def receipt_bindings(originals, finals):
    expected = {}
    for row in originals:
        cid = bytes.fromhex(hash64(row["claim"]))
        block = bytes.fromhex(hash64(row["original"]["block"]))
        require(cid not in expected, "repeated Original")
        expected[cid] = {b"R" + cid: block + struct.pack("<Q", unsigned(row["deadline"])),
                         b"FOW1G14A" + cid: block}
    require(expected, "no Originals")
    subjects = set()
    for row in finals:
        cid = bytes.fromhex(hash64(row["claim"]))
        marker = bytes.fromhex(hash64(row["finalMarker"]))
        require(cid in expected and marker not in subjects, "unknown Original or repeated Final")
        subjects.add(marker)
        value = struct.pack("<64s64s64s64s64sI64sQ", cid, bytes.fromhex(hash64(row["approval"]["block"])),
                            bytes.fromhex(hash64(row["actor"])), bytes.fromhex(hash64(row["duty"])),
                            bytes.fromhex(hash64(row["miner"]["txid"])), unsigned(row["miner"]["index"], 32),
                            bytes.fromhex(hash64(row["payout"])), unsigned(row["finalDaa"]))
        require(sha256(value).hexdigest() == row["receiptSha256"], "Final receipt fields changed")
        expected[cid][b"FOW1G14F" + marker] = value
    return expected


def verify_transition(before, after, bindings):
    for key, value in bindings.items():
        require(key not in before and after.get(key) == value, "receipt not created on recorded edge")


def check_inventory(state, root, rows):
    registry = state["claims"]["parentCollections"]["claims"]
    require(registry["root"] == root and unsigned(registry["count"]) == len(rows)
            and registry["rowSha256"] == {k.hex(): v for k, v in rows.items()}, "wrong parent inventory")

    class SavedKernel:
        def call(self, method, params):
            require(method == "getPalwKernelRows" and not params["hasCursor"], "unexpected Kernel query")
            return dict(state["kernel"], available=True, more=False)

    # Re-run the actual page verifier over the saved row stream. The trusted
    # restart record pins the reported ledger root, which is not reconstructed.
    require(kernel_rows(SavedKernel(), state["cut"]["virtualDaa"]) == state["kernel"], "Kernel inventory changed")


def check_current(state, expected, closing):
    """Only diagnose available-but-absent detail and lifecycle for this route."""
    observed = state["claims"]
    views = state["inventoryViews"]
    require(set(observed["claims"]) == {cid.hex() for cid in expected}, "different Original inventory")
    now = max(unsigned(state["cut"]["virtualDaa"]), unsigned(state["tip"]["daa"]) + 1)
    require(observed["nowDaa"] == now and observed["virtualDaa"] == state["cut"]["virtualDaa"],
            "different current clock")
    registry = observed["parentCollections"]["claims"]["rowSha256"]
    require(not views["missing"] and set(views["executors"]) == set(views["details"]) == set(registry),
            "current inventory incomplete or changed at sink")
    kernel = {(row["table"], bytes.fromhex(row["key"])): bytes.fromhex(row["row"]) for row in state["kernel"]["rows"]}
    require(len(kernel) == len(state["kernel"]["rows"]), "duplicate Kernel row")
    gaps = {}
    for cid, bindings in expected.items():
        key = cid.hex()
        current = observed["claims"][key]
        court = current["court"]
        require(key not in registry and key not in views["vestingOnly"] and current["detail"] is None
                and current["lifecycle"] is None and court["claimHeld"] is False and court["claimId"] == key,
                "contradictory current Claim")
        require(court["selectedBlock"] == state["tip"]["block"] and court["nowDaa"] == now, "Court cut changed")
        contract = court["winnerCourtContract"]
        receipt = bindings[b"R" + cid]
        require(contract["originalBlock"] == receipt[:64].hex()
                and unsigned(contract["originalDeadlineExclusive"]) == int.from_bytes(receipt[64:], "little"),
                "current Court contract mismatch")
        # palw_security_certification_v1.rs, palw_user_status_v1.rs
        digest = blake2b(b"kernel-route-claim-v1" + cid, key=b"misaka-palw/security-certification/id/v1").digest()
        require(all((136, p + digest) not in kernel for p in (b"K", b"H")), "unreported lifecycle row")
        for kind in ("detail", "lifecycle"):
            gaps[key + "/" + kind] = "not-found-at-current-tip"
        for k, v in bindings.items():
            require(closing.get(k) == kernel.get((212, k)) == v, "receipt not retained")
        for rows in (closing, {k: v for (t, k), v in kernel.items() if t == 212}):
            matches = {k for k, v in rows.items() if k.startswith(b"FOW1G14F") and v[:64] == cid}
            require(matches == {k for k in bindings if k.startswith(b"FOW1G14F")}, "unmatched Final")
    require(observed["missing"] == gaps and observed["complete"] is False, "other missing or unavailable view")


def diagnose(path_rpc, event_rpc, state, history):
    """Verify one receipt-only history without altering the original run verdict."""
    originals, finals = history["originals"], history["finals"]
    expected = receipt_bindings(originals, finals)
    tip = state["tip"]
    require(tip["block"] == state["cut"]["sink"] == state["claims"]["block"], "different cut")
    earliest = min((row["original"] for row in originals), key=lambda h: h["blue"])
    path = selected_path(path_rpc, tip, earliest, expected)
    for row in originals + finals:
        cid = bytes.fromhex(row["claim"])
        final = "finalMarker" in row
        parent = row["committedParent"] if final else row["original"]
        child = row["child"]
        require(child["parent"] == parent["block"], "non-adjacent event headers")
        if final:
            original = next(r["original"] for r in originals if r["claim"] == row["claim"])
            approval = row["approval"]
            require(row["original"] == original and path[approval["block"]][0] == approval
                    and original["blue"] < approval["blue"] <= parent["blue"]
                    and approval["daa"] <= row["finalDaa"] <= parent["daa"], "incorrect approval order")
            keys = [b"FOW1G14F" + bytes.fromhex(row["finalMarker"])]
        else:
            keys = [b"R" + cid, b"FOW1G14A" + cid]
        verify_transition(court_edge(event_rpc, path, parent), court_edge(event_rpc, path, child),
                          {key: expected[cid][key] for key in keys})
    root, rows = _parent_rows(event_rpc, tip, "claims")
    require(path[tip["block"]] == (tip, root), "closing parent changed")
    check_inventory(state, root, rows)
    closing = read_committed_court_rows(event_rpc, dict(tip, parentStateRoot=tip["palwCommitment"]))
    check_current(state, expected, closing)
    return dict(selectedHeaders=len(path), firstBlue=earliest["blue"], lastBlue=tip["blue"],
                originalReceipts=len(originals), finalReceipts=len(finals), chainRowsForOriginals=0,
                currentViewsMissing=state["claims"]["missing"], liveQualification=False)
