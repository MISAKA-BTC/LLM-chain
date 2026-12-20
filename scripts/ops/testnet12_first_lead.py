"""Prepare the unsigned Testnet12 first-Lead profile from an agreed seven-model snapshot.

Call with four separately pinned RPC observations. This does not sign, install,
or reinterpret an allocation. The native fold checks its own selected history.
"""
from testnet12_public_fence_preflight import digest64, require, uint, validate_model_ids
from testnet12_mad2_handoff import same
from testnet12_mad2_producer import FIRST_FROM, SPAN, epoch


def candidate(observations, roster, predecessor):
    validate_model_ids(roster)
    require(len(roster) == 7 and len(observations) == 4, "expected seven models and four peers")
    peers = [who for who, _ in observations]
    snap = observations[0][1]
    require(len({p["peer"] for p in peers}) == 4 and all(
        p["peer"] and uint(p["importEpoch"]) and all(p[k] == predecessor[k] for k in ("genesis", "params", "schedule"))
        for p in peers) and all(same(s, snap) for _, s in observations), "different predecessor, peers or snapshots")
    cp = snap["point"]
    daa = cp["daa"]
    require(uint(daa) and uint(cp["blue"]) and digest64(cp["block"]) and FIRST_FROM-SPAN <= daa < FIRST_FROM-100,
            "no normal Fence before initial allocation")
    require(set(snap["models"]) == set(roster) and snap["budget"]["tipBlock"] == cp["block"]
            and snap["budget"]["epoch"]["index"] == epoch(daa)
            and snap["budget"]["nextAllocationEpochDaa"] == FIRST_FROM, "different allocation or model roster")
    a = snap["allocation"]
    require(a["tipBlock"] == cp["block"] and a["assigned"] is True and a["bondActive"] is True and a["effective"] == []
            and same(a["sequence"], 1) and a["pendingSinceEpoch"] == 19 and a["pendingPromotionEpoch"] == 21
            and a["pendingPromotionDaa"] == FIRST_FROM and a["pending"], "no matching first pending assignment")
    eligible = {k for k, m in snap["models"].items() if m["marketExists"] and m["effectiveAdmissionYes"] is True}
    rows = snap["opening"]
    require(len(rows) == len(eligible) and {r["model"] for r in rows} == eligible, "missing or duplicate opening evidence")
    seen = {}
    scores = {}
    for row in rows:
        blue, block = row["blue"], row["block"]
        require(digest64(block) and uint(blue) and 0 < blue <= cp["blue"] and uint(row["daa"]) and row["daa"] <= daa
                and same(row["generation"], 1) and isinstance(row["tags"], list) and "4d41443251433033" in row["tags"]
                and scores.setdefault(blue, row["daa"]) == row["daa"]
                and seen.setdefault(blue, block) == block, "inconsistent opening receipt")
    require(len(set(seen.values())) == len(seen), "duplicated opening block")
    ordered = [scores[b] for b in sorted(scores)]
    require(ordered == sorted(ordered), "opening DAA regressed on selected history")
    require(len({part["model"] for part in a["pending"]}) == len(a["pending"]),
            "duplicate model in pending assignment")
    for part in a["pending"]:
        model = part["model"]
        require(model in eligible and snap["models"][model]["miningAuthorized"] is True
                and snap["models"][model]["selectedEpochAllocation"] is None
                and uint(part["amountSompi"]) and part["amountSompi"] > 0, "unverified pending model")
    return dict(prior_params=predecessor["params"], prior_schedule=predecessor["schedule"],
                genesis=predecessor["genesis"], activation_daa=daa+100,
                openings=[[blue, seen[blue]] for blue in sorted(seen)]+[None]*(7-len(seen)))
