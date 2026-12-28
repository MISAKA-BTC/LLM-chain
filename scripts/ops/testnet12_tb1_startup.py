"""Read-only RC3 startup and restart. Never sign the illustrative preview."""
from concurrent.futures import ThreadPoolExecutor
from functools import partial

import testnet12_tb1_initial_review as initial
import testnet12_tb1_rc3 as rc
from testnet12_mad2_handoff import same
from testnet12_public_fence_observe import read_view
from testnet12_public_fence_preflight import digest64, require, uint


def route(view, candidate_blue, candidate_daa):
    """Use committee evidence before checking resources that an existing duty may have spent."""
    def action(stage, reason):
        return dict(stage=stage, reason=reason, signingAuthorized=False, submitted=False)

    bootstrap = view["bootstrapPreparation"]
    recovery = view["initialRecovery"]
    timing = view["timing"]
    if (not uint(candidate_blue) or not uint(candidate_daa)
            or not uint(view.get("selectedTipBlueScore")) or not uint(view.get("nowDaa"))
            or candidate_blue <= view["selectedTipBlueScore"] or candidate_daa < view["nowDaa"]):
        return action("Hold", "CandidateClockMismatch")
    if bootstrap["state"] not in ("prepared", "absent") or recovery["state"] not in ("authorized", "absent"):
        return action("Hold", "HistoryUnavailable")
    if recovery["state"] == "authorized":
        if bootstrap != dict(state="absent", block=None):
            return action("Hold", "ConflictingPreparation")
        if not recovery.get("authorizationBlock"):
            return action("Hold", "HistoryUnavailable")
        if recovery.get("profile") == "commonBondDuties":
            current = view.get("currentGeneration")
            if not isinstance(current, dict):
                return action("Hold", "HistoryUnavailable")
            phase = current.get("stage")
            if phase in ("CertificateExpired", "ScheduleRefused", "SuccessorExpired", "RoleExpired"):
                return action("Hold", phase)
            deadline = current.get("roleDeadlineExclusiveDaa")
            if (not digest64(current.get("assignment")) or not digest64(recovery.get("assignment"))
                    or not uint(current.get("generation")) or not uint(recovery.get("generation"))
                    or current["generation"] < recovery["generation"]
                    or ((current["generation"] == recovery["generation"]) != (current["assignment"] == recovery["assignment"]))
                    or current.get("signingAuthorized") is not False
                    or not uint(deadline) or not deadline):
                return action("Hold", "HistoryUnavailable")
            # An old RPC stage refers to the selected tip. A new candidate can
            # already be beyond the deadline, even before that stage changes.
            if phase in ("WaitingForService", "RecheckSuccessorStart"):
                successor = current.get("successor")
                if (not isinstance(successor, dict) or "refusal" in successor
                        or not uint(successor.get("keysRegistered")) or successor["keysRegistered"] != 4
                        or not all(digest64(successor.get(k)) for k in
                                   ("assignment", "authority", "resultBlock", "certificateBlock", "commitment"))
                        or successor["assignment"] == current["assignment"]):
                    return action("Hold", "MissingSuccessorCertificate")
                start, end = successor.get("serviceFromDaa"), successor.get("serviceUntilExclusive")
                if not uint(start) or not uint(end) or max(start, deadline) >= end:
                    return action("Hold", "InvalidSuccessorWindow")
                if candidate_daa >= end:
                    return action("Hold", "SuccessorExpired")
                if phase == "RecheckSuccessorStart":
                    if view["nowDaa"] < max(start, deadline):
                        return action("Hold", "PrematureSuccessorStart")
                    return action("ReviewSuccessor", phase)
                return action("RestoreOriginal", phase)
            if phase not in ("AwaitingInitialKeys", "AwaitingRoleFreeze", "AwaitingRolePublication",
                             "AwaitingSuccessorKeys", "AwaitingCertificate"):
                return action("Hold", "HistoryUnavailable")
            if phase in ("AwaitingSuccessorKeys", "AwaitingCertificate"):
                # A selected predecessor can expire before ROLE. Keep the
                # historical fallback only for responses predating this field.
                successor = current.get("successor")
                if isinstance(successor, dict) and "certificateDeadlineExclusiveDaa" in successor:
                    end = successor["certificateDeadlineExclusiveDaa"]
                    if not uint(end) or not 0 < end <= deadline:
                        return action("Hold", "InvalidCertificateDeadline")
                    deadline = end
                elif "roleProtection" in current:
                    return action("Hold", "MissingCertificateDeadline")
            if candidate_daa >= deadline:
                return action("Hold", "CertificateExpired" if phase in ("AwaitingSuccessorKeys", "AwaitingCertificate")
                              else "RoleExpired")
            return action("RestoreOriginal", phase)
        if "profile" in recovery or view.get("currentGeneration") is not None:
            return action("Hold", "HistoryUnavailable")
        return action("RestoreOriginal", "InitialRecoveryConsumed")
    if bootstrap["state"] == "prepared":
        if not bootstrap.get("block"):
            return action("Hold", "HistoryUnavailable")
        return action("RestoreOriginal", "PreparedBootstrap")
    if bootstrap != dict(state="absent", block=None) or recovery != dict(state="absent"):
        return action("Hold", "AmbiguousHistory")
    if timing["preparationWindowAtTip"] == "before":
        return action("Wait", "BeforePreparation")
    if timing["preparationWindowAtTip"] == "ready_parent":
        if candidate_blue != timing["preparationCandidateBlue"]:
            return action("Hold", "MissingBluePosition")
        if candidate_daa >= timing["execReleaseFromDaa"]:
            return action("Hold", "PreparationDeadline")
        return action("ReviewBootstrap", "ExactPreparationPosition")
    if timing["preparationWindowAtTip"] != "expired":
        return action("Hold", "UnknownPreparation")
    if timing["execReleaseWindowAtTip"] != "expired":
        return action("Wait", "OriginalWindowOpen")
    return action("ReviewInitialRecovery", "ExpiredUnusedBootstrap")


def collect(peers, expected, original, profile, release, *, preview_peers=None):
    """Re-run on every reconnect. A changed tip, import or virtual parent invalidates the entire read."""
    identity, stage = rc.pins(original, profile, release)
    require(len(peers) == len(expected) == 4 and len({w["peer"] for w in expected}) == 4, "missing RC3 peers")
    plan, *_ = initial.sources()

    def read(peer, expected_peer):
        who, cp, parents = rc.preview._pin(peer, identity)
        require(same(who, expected_peer), "different RC3 service")
        boundary = rc.preview.boundary(peer)
        root = rc.preview.post_root(peer, dict(cp, **identity), who["importEpoch"])
        candidate = rc.preview.read_candidate(peer, dict(cp, **identity), root, boundary)
        view = read_view(peer, "tb1-committee", plan["planBorshHex"])
        require(view["kind"] == "palwTb1Committee" and view["network"] == "testnet-12"
                and view["timingInput"] == "verified_plan" and view["tb1BootstrapPlanId"] == plan["planId"]
                and (view["selectedTip"], view["selectedTipBlueScore"], view["nowDaa"]) == (cp["block"], cp["blue"], cp["daa"])
                and sorted(parents) == candidate["parents"] and boundary["sink"] == cp["block"]
                and boundary["importState"]["importSessionEpoch"] == who["importEpoch"]
                and same(rc.preview._pin(peer, identity), (who, cp, parents)), "changed startup pin")
        return dict(point=cp, committee=view, candidate=candidate)

    def fleet(pool):
        rows = list(pool.map(read, peers, expected))
        require(all(same(rows[0], row) for row in rows), "different startup evidence")
        return rows[0]

    with ThreadPoolExecutor(5) as pool:
        children = list(pool.map(partial(rc.crossing, stage=stage), peers))
        require(all(same(children[0], c) for c in children), "different RC3 crossings")
        first = fleet(pool)
        candidate = first["candidate"]
        state = route(first["committee"], candidate["blue"], candidate["daa"])
        require(first["point"]["blue"] > children[0]["blue"] and first["point"]["daa"] >= children[0]["daa"],
                "startup predates activation")
        result = dict(first, **state, matchingPeers=4, crossing=children[0])
        if state["stage"] == "ReviewInitialRecovery":
            # A websocket carries a single request stream. An independent set of
            # channels lets the two read-only reviews share a short stable tip.
            def trial(channels):
                return rc.collect(channels, expected, original, profile, release, mode=rc.preview.POST_ENROLLMENT)
            future = None
            if preview_peers is not None:
                require(len(preview_peers) == 4 and len({id(c) for c in (*peers, *preview_peers)}) == 8,
                        "need independent preview connections")
                future = pool.submit(trial, preview_peers)
            rows = list(pool.map(partial(initial.sample, identity=identity), peers))
            inventory = initial.summarize(rows, identity=identity)
            require(all(same(row["who"], who) and row["data"]["virtualParents"] == candidate["parents"]
                        for row, who in zip(rows, expected)) and same(inventory["point"], first["point"])
                    and same(inventory["committee"], first["committee"]), "changed recovery inventory")
            preview = future.result() if future else trial(peers)
            require(same(preview["candidate"], candidate) and same(preview["point"], dict(first["point"], **identity))
                    and preview["adopted"] is preview["signingAuthorized"] is preview["submitted"] is False,
                    "different recovery preview")
            result.update(inventory=inventory, preview=preview)
        require(same(first, fleet(pool)), "startup changed during review")
        return result


def reconnect(ports, expected, original, profile, release, *, attempts=1):
    """Discard every connection and observation as a unit. Never learn new identities on retry."""
    from contextlib import ExitStack, closing
    from time import sleep
    from misaka_wrpc_json import WsRpc, WsRpcError

    identity, _ = rc.pins(original, profile, release)
    require(len(ports) == len(set(ports)) == 4 and all(uint(p) and 0 < p <= 65535 for p in ports)
            and uint(attempts) and 1 <= attempts <= 16, "invalid RC3 ports or attempts")
    require(len(expected) == 4 and len({w["peer"] for w in expected}) == 4
            and all(w["peer"] and uint(w["importEpoch"]) and all(w[k] == v for k, v in identity.items())
                    for w in expected), "invalid RC3 identities")
    for attempt in range(attempts):
        try:
            with ExitStack() as stack:
                def channels():
                    return [stack.enter_context(closing(WsRpc(port=p, timeout=60))) for p in ports]
                return collect(channels(), expected, original, profile, release, preview_peers=channels())
        except (OSError, EOFError, WsRpcError, ValueError):
            if attempt + 1 == attempts:
                raise
            sleep(min(2**attempt, 8))


def main():
    import argparse
    from pathlib import Path
    from testnet12_mad2_payments import canonical, document, private_directory, retained

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ports", type=int, nargs=4, required=True, help="four authenticated local RC3 forwards in peer order")
    parser.add_argument("--peers", type=Path, required=True, help="JSON object with peers array of pinned peer, importEpoch, genesis, params and schedule")
    for name in ("original", "profile", "release", "out"):
        parser.add_argument("--"+name, type=Path, required=True)
    parser.add_argument("--holders", type=Path, help="ordered inventory from the four authenticated custodians")
    parser.add_argument("--attempts", type=int, default=1)
    args = parser.parse_args()
    out = args.out.absolute()
    private_directory(out.parent)
    expected = document(args.peers.read_bytes())["peers"]
    result = reconnect(args.ports, expected, args.original.read_bytes(), args.profile.read_bytes(),
                       args.release.read_bytes(), attempts=args.attempts)
    require(result["signingAuthorized"] is result["submitted"] is False, "not a read-only observation")
    if args.holders and result["stage"] == "ReviewInitialRecovery":
        from testnet12_tb1_holder_review import review
        result["holders"] = review(document(args.holders.read_bytes()), expected)
    retained(out, canonical(dict(peers=expected, observation=result)))
    print(result["stage"], result["reason"], result["point"]["daa"], result["candidate"]["blue"],
          "matchingPeers", result["matchingPeers"], "unsigned")
    return 2 if result["stage"] == "Hold" else 0


if __name__ == "__main__":
    raise SystemExit(main())
