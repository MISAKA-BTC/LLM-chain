"""Observe the ordinary T12 selected tip before FirstEnrollmentV1.

The selected header commits its parent. Kernel pages and the optional native
post-state view are separate RPC reads. Even four matching samples are not an
atomic snapshot, an approved anchor, or evidence of a crossing.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
import json
from pathlib import Path
import sys

sys.path.append(str(Path(__file__).resolve().parents[1] / "drills"))
from misaka_wrpc_json import WsRpc
from palw_fleet_pin import observe
from smol_admission_carriers import ADDRESS
from testnet12_reopen import boundary, kernel_rows
import testnet12_public_fence_preflight as gate
from testnet12_public_fence_preflight import require

VIEW = "minimal-resident-state-v1"


def post_root(peer, point, epoch):
    reply = peer.call("getPalwFenceSchedule", dict(view=VIEW, key=point["block"]))
    require(reply["available"] is True and reply["found"] is True and gate.uint(reply["nowDaa"])
            and reply["nowDaa"] == point["daa"], "native_observation_unavailable")
    row = json.loads(reply["viewJson"], object_pairs_hook=gate.unique_object)
    require(row["kind"] == VIEW and type(row["version"]) is int and row["version"] == 1
            and row["readOnly"] is True and row["found"] is True and row["selectedBlock"] == point["block"]
            and row["selectedDaa"] == str(point["daa"]) and row["selectedBlue"] == str(point["blue"])
            and row["importEpoch"] == str(epoch) and row["genesis"] == point["genesis"]
            and row["consensusParamsId"] == point["params"] and row["consensusScheduleId"] == point["schedule"]
            and row["nativeMinimalActivation"] is None and row["configuredMinimalActivation"] is None
            and gate.digest64(row["nativePostStateRoot"]), "wrong_native_post_state")
    return row["nativePostStateRoot"]


def check_candidate(candidate, point, root, virtual):
    """The header commits the prospective parent's post-state, not its own state."""
    require(isinstance(candidate, dict) and set(candidate) == {"blue", "daa", "parents", "palwStateRoot"}
            and gate.uint(candidate["blue"]) and candidate["blue"] > point["blue"]
            and gate.uint(candidate["daa"]) and candidate["daa"] == virtual >= point["daa"]
            and gate.digest64(root) and candidate["palwStateRoot"] == root, "wrong_mad2_candidate_clock_or_root")
    parents = candidate["parents"]
    require(isinstance(parents, list) and point["block"] in parents and all(gate.digest64(h) for h in parents)
            and parents == sorted(set(parents)), "invalid_mad2_candidate_parents")


def read_candidate(peer, point, root, cut):
    # No work is submitted. Only consensus inputs common to all four nodes are compared.
    reply = peer.call("getBlockTemplate", dict(payAddress=ADDRESS, extraData=[]))
    return candidate_from_reply(reply, point, root, cut)


def candidate_from_reply(reply, point, root, cut):
    require(reply["isSynced"] is True, "unsynced_mad2_template")
    header = reply["block"]["header"]
    levels = header["parentsByLevel"]
    require(isinstance(levels, list) and levels and isinstance(levels[0], list)
            and all(gate.digest64(h) for h in levels[0]), "bad_mad2_template_parents")
    candidate = dict(blue=header["blueScore"], daa=header["daaScore"],
                     parents=sorted(levels[0]), palwStateRoot=header["palwStateRoot"])
    check_candidate(candidate, point, root, cut["virtualDaa"])
    require(candidate["parents"] == cut["parents"], "changed_mad2_virtual_parents")
    return candidate


def sample(peer, node, point, legacy, *, phase=lambda name: None):
    phase("clock")
    cut = boundary(peer)
    epoch = node["importEpoch"]
    for actual, expected, reason in (
        (cut["sink"], point["block"], "sink_changed"),
        (cut["virtualDaa"], node["virtualDaa"], "virtual_changed"),
        (cut["importState"]["importSessionEpoch"], epoch, "import_changed"),
    ):
        if actual != expected:
            phase(reason)
            require(False, "different_kernel_owner")
    phase("post_root")
    root = None if legacy else post_root(peer, point, epoch)
    phase("kernel")
    kernel = kernel_rows(peer, cut["virtualDaa"])
    phase("candidate")
    candidate = None if legacy else read_candidate(peer, point, root, cut)
    if not legacy:
        phase("post_recheck")
        require(post_root(peer, point, epoch) == root, "post_state_changed")
    phase("closing")
    end = boundary(peer)
    if end != cut:
        for key, reason in (("sink", "sink_changed"), ("virtualDaa", "virtual_changed"),
                            ("importState", "import_changed"), ("parents", "parents_changed")):
            if end.get(key) != cut.get(key):
                phase(reason)
                break
        require(False, "kernel_owner_changed")
    phase("history")
    rows = {bytes.fromhex(r["key"]): bytes.fromhex(r["row"]) for r in kernel["rows"] if r["table"] == 212}
    return dict(nativePostStateRoot=root, candidate=candidate, history=gate.history_counts(rows), courtRows=len(rows),
                kernel={k: kernel[k] for k in ("totalRows", "rowsSha256", "ledgerRoot", "auxRoot")})


def collect(peers, *, legacy=False):
    require(len(peers) == 4 and type(legacy) is bool, "four_peers_required")
    block = peers[0].call("getBlockDagInfo")["sink"]
    return collect_phases(peers, block, observe, sample, legacy=legacy)


def collect_phases(peers, block, read_fleet, read_view, *, legacy=False):
    """All four confirmations must finish before sampling and again after sampling."""
    require(len(peers) == 4 and type(legacy) is bool, "four_peers_required")
    with ThreadPoolExecutor(4) as pool:
        def snapshot():
            report = read_fleet(peers, block, map_peers=pool.map, include_selected_daa=True, include_parent_daa=True)
            at, _, scores = gate.selected_snapshot(report)
            require(len(set(scores.values())) == 1, "different_virtual_daa")
            return at, report

        start, before = snapshot()
        cp = before["checkpoint"]
        views = list(pool.map(lambda peer, node: read_view(peer, node, cp, legacy), peers, before["nodes"]))
        end, after = snapshot()
    require(start <= end and before["nodes"] == after["nodes"] and cp == after["checkpoint"], "fleet_changed")
    require(all(row == views[0] for row in views), "different_tip_views")
    peer_views = [dict(peer=node["peer"], importEpoch=node["importEpoch"], **view)
                  for node, view in zip(before["nodes"], views)]
    return dict(before=before, after=after, peerViews=peer_views, matchingPeers=4,
                diagnosticOnly=True, atomicSnapshot=False,
                activationAllowed=False, signingAuthorized=False, crossingVerified=False,
                originalTermExpired=cp["daa"] >= gate.ORIGINAL_SERVICE_END, **views[0])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ports", type=int, nargs=4, required=True)
    parser.add_argument("--legacy-kernel-only", action="store_true",
                        help="Old nodes lack the native tip view. Report a null post-state root.")
    args = parser.parse_args()
    require(len(set(args.ports)) == 4 and all(0 < port < 65536 for port in args.ports), "invalid_ports")
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc(port=p, timeout=120))) for p in args.ports]
        result = collect(peers, legacy=args.legacy_kernel_only)
    print(json.dumps(result, sort_keys=True, allow_nan=False))


if __name__ == "__main__":
    main()
