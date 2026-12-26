"""Offline RC3 carrier census and unsigned G1 selected-edge timing sensitivity.

The compact capture contains prefixes, masses and input references, not
authenticated bodies. No RPC, signature, recovery request or origin selection.
Unknown evidence invalidates this narrow diagnostic rather than being treated
as either a free slot or a confirmed collision.
"""
import argparse
from collections import Counter
from hashlib import sha256
from itertools import pairwise
import json
from pathlib import Path
import re

from testnet12_first_lead_history import RC3
from testnet12_mad2_first_preflight import document
from testnet12_mad2_handoff import same
from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_edge_review import compare_openings
from testnet12_tb1_history import ADOPTED_STAGE_POLICY_ID, reviewed_stage_policy
from testnet12_tb1_ready_room import stage_rates

POLICY = Path(__file__).resolve().parents[2] / "docs/evidence/palw/testnet12-tb1-stage-policy-ready-replay-candidate.json"
LIMIT = 500_000  # config/params.rs, each of compute, transient and storage
LIFECYCLE = "4b" + "00"*19
# palw_lifecycle_objects_v2.rs and palw_state_v2.rs. All three are outside
# candidate_carriage::is_primary_transition_tag and the common ROLE controls.
PREFIXES = {"010031": "ReceiptLicensedV2", "010032": "SeatReadinessProvedV2", "01006e": "KernelRouteV1"}


def _outpoint(value):
    require(isinstance(value, str) and re.fullmatch(r"[a-f0-9]{128}:(?:0|[1-9][0-9]{0,9})", value)
            and int(value[129:]) < 2**32 and digest64(value[:128]), "invalid outpoint")
    return value


def _funding(summary):
    # Only these five input references enter the comparison or leave this function.
    seats = summary["seats"]
    require(isinstance(seats, list) and len(seats) == 4, "expected four seat inputs")
    points = set()
    for source in (summary["initialRecoveryInput"], *(s["initialInput"] for s in seats)):
        inputs = source["inputs"]
        require(isinstance(inputs, list) and len(inputs) == 1, "expected one initial input")
        points.add(_outpoint(inputs[0]["outpoint"]))
    require(len(points) == 5, "reused initial input")
    return points


def _bind(chain, subnets, carriers, source):
    peers, rows = chain["peers"], chain["trace"]
    require(carriers["source"] == source and all(c["diagnosticOnly"] is True and same(c["peers"], peers)
            for c in (chain, subnets, carriers)), "unbound capture")
    require(len(peers) == len({p["peer"] for p in peers}) == 4
            and all(isinstance(p["peer"], str) and p["peer"].strip() and uint(p["importEpoch"])
                    and all(p[k] == v for k, v in RC3.items()) for p in peers), "expected four distinct RC3 peers")
    require(isinstance(rows, list) and rows and isinstance(carriers["trace"], list)
            and len(rows) == len(carriers["trace"]), "incomplete carrier coverage")
    for r in rows:
        require(isinstance(r, list) and len(r) == 7 and digest64(r[0]) and digest64(r[4])
                and all(uint(r[k]) for k in (1, 2, 3, 5, 6)) and r[5] > 0 and r[6] in (6, 8), "invalid header")
    require(len({rows[0][4], *(r[0] for r in rows)}) == len(rows)+1 and all(
        a[0] == b[4] and a[1] < b[1] and 0 <= b[2]-a[2] <= 1 and a[3] <= b[3]
        for a, b in pairwise(rows)), "broken selected history")
    for observations, r in zip(chain["anchors"], (rows[0], rows[-1]), strict=True):
        for peer, (pin, point, parents) in zip(peers, observations, strict=True):
            require(same(pin, peer) and same([point, parents], observations[0][1:])
                    and same([point[k] for k in ("block", "blue", "daa", "parent")], [r[0], r[1], r[2], r[4]])
                    and isinstance(parents, list) and r[0] in parents and all(map(digest64, parents))
                    and len(set(parents)) == len(parents), "different endpoint")
    # The sparse subnet index includes the two endpoint coinbase-only rows.
    expected = {str(i) for i, r in enumerate(rows) if r[5] > 1 or i in (0, len(rows)-1)}
    require(isinstance(subnets["subnets"], dict) and set(subnets["subnets"]) == expected, "incomplete subnet index")
    return rows


def _inventory(rows, subnets, capture, funding):
    kinds, seen, masses = Counter(), set(), []
    for i, (r, block) in enumerate(zip(rows, capture, strict=True)):
        txs = block["tx"]
        require(r[0] == block["block"] and isinstance(txs, list) and len(txs)+1 == r[5]
                and subnets.get(str(i), []) == [LIFECYCLE]*len(txs), "mismatched carrier or subnet")
        require(block["marker"] == "empty" and uint(block["extraLen"]) and block["extraLen"] == 0,
                "unsupported coinbase marker")
        totals = [0, 0, 0]
        for tx in txs:
            tag, mass, refs = tx["tag"], tx["mass"], tx["inputs"]
            require(isinstance(tag, str) and re.fullmatch("[a-f0-9]{16}", tag) and tag[:6] in PREFIXES,
                    "unsupported lifecycle prefix")
            kinds[PREFIXES[tag[:6]]] += 1
            require(isinstance(refs, list) and refs, "missing transaction input")
            for ref in refs:
                require(_outpoint(ref) not in seen, "duplicate observed outpoint")
                seen.add(ref)
            require(isinstance(mass, list) and len(mass) == 3 and all(map(uint, mass))
                    and min(mass[:2]) > 0, "invalid mass vector")
            totals = [a+b for a, b in zip(totals, mass, strict=True)]
        require(max(totals) <= LIMIT, "block exceeds mass limit")
        masses.append(totals)
    return dict(blocks=len(rows), lifecycleBlocks=sum(r[5] > 1 for r in rows),
                transactions=sum(kinds.values()), prefixes=kinds, observedInputs=len(seen),
                initialInputs=len(funding), overlappingInitialInputs=len(funding & seen),
                maxNonCoinbaseMass=dict(zip(("compute", "transient", "storage"), map(max, zip(*masses)))),
                primaryTagHits=0, roleControlTagHits=0, nonemptyMarkers=0), masses


def _sensitivity(rows, masses):
    # Same 155 DAA horizon and unadopted edge experiment as edge_review.
    starts = [i for i, r in enumerate(rows) if rows[-1][2]-r[2] >= 155]
    require(starts and len(starts)*900 <= 10_000_000, "insufficient or excessive history")
    profile = document(POLICY.read_bytes())
    reviewed_stage_policy(profile, ADOPTED_STAGE_POLICY_ID, 3300)
    phases = profile["phases"]
    rates = {k: stage_rates(phases[k]) for k in ("EXEC", "PANEL", "ROLE")}
    singleton = {i for i, r in enumerate(rows) if r[5] > 1}
    cases = {}
    def trial(name, busy):
        outcomes = compare_openings(rows, rates, starts, respect_busy=True, occupied_indices=busy)["outcomes"]
        cases[name] = dict(excludedBlocks=len(busy), outcomes=outcomes)
    trial("ignoreTraffic", set())
    trial("allLifecycleExclusive", singleton)
    trial("allLifecycleOrNonHeartbeat", singleton | {i for i, r in enumerate(rows) if r[6] != 8})
    # Uniform envelope per edge, not an actual packet. Columns 0 and 1
    # are compute and transient. The third stage column is NOT storage.
    maxima = [max(row[k] for lane in phases.values() for row in lane) for k in (0, 1)]
    for name, pair in (("execFreeze", phases["EXEC"][5][:2]), ("roleFreeze", phases["ROLE"][5][:2]),
                       ("largestPhase", maxima), ("wholePartition", profile["partition"][:2])):
        busy = {i for i, m in enumerate(masses) if any(m[k]+pair[k] > LIMIT for k in (0, 1))}
        trial(name, busy)
        cases[name]["addedMass"] = dict(compute=pair[0], transient=pair[1])
    return dict(origins=len(starts), uniformExclusions=cases)


def _fixed_window(chain, masses):
    """Retain exclusivity for controls. Only VSS slots use stage-specific headroom.

    Unlike single-lifecycle controls, these four stages may have residual
    compute/transient headroom. This says nothing about joint admission,
    coinbase mass, storage charges or whether any packet will be delivered.
    """
    from testnet12_tb1_first_window import review as fixed_review
    profile = document(POLICY.read_bytes())
    reviewed_stage_policy(profile, ADOPTED_STAGE_POLICY_ID, 3300)
    blocks = {}
    for name in ("EXEC", "PANEL"):
        blocks[name] = [
            {i for i, mass in enumerate(masses)
             if any(mass[k] + envelope[k] > LIMIT for k in (0, 1))}
            for envelope in profile["phases"][name][1:5]
        ]
    return fixed_review(chain, stage_blocks=blocks, compare_spare=True)


def review(chain_raw, subnet_raw, carrier_raw, summary_raw):
    from testnet12_tb1_carrier_screen import compare
    source = sha256(chain_raw).hexdigest()
    subnets, carriers = document(subnet_raw), document(carrier_raw)
    chain = document(chain_raw)
    rows = _bind(chain, subnets, carriers, source)
    observed, masses = _inventory(rows, subnets["subnets"], carriers["trace"], _funding(document(summary_raw)))
    return dict(diagnosticOnly=True, signingAuthorized=False, admissionProven=False, publicRuleSelected=False,
                source=source, subnetSha256=sha256(subnet_raw).hexdigest(), carrierSha256=sha256(carrier_raw).hexdigest(),
                fixedBlueTimingOnly=_fixed_window(chain, masses),
                sharedFirstJobScreen=compare(chain, masses=masses) if len(rows) >= 342 else None,
                observed=observed, unsignedEdgeTimingOnly=_sensitivity(rows, masses),
                limits=["Compact observations only. No body replay or current UTXO availability check.",
                        "Single-lifecycle recovery, keys, Joint Ready and short freeze still need exclusive room.",
                        "Fixed Blue header margins describe timing before recovery, bindings and VSS interference.",
                        "Counting committed PALW headers for VSS is hypothetical. No coinbase or storage allowance.",
                        "Timing trials do not validate real packets, funding, storage, Court capacity or Final."])


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    for arg in ("chain", "subnets", "carriers", "summary"):
        cli.add_argument(arg, type=Path)
    a = cli.parse_args()
    try:
        report = review(*(p.read_bytes() for p in (a.chain, a.subnets, a.carriers, a.summary)))
    except (KeyError, TypeError, IndexError, ValueError, OSError):
        cli.error("invalid, incomplete or unsupported capture")
    print(json.dumps(report, sort_keys=True, indent=2))


if __name__ == "__main__":
    main()
