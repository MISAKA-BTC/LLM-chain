"""Assemble the 316 DAA isolated prepare-duty plan from public inputs.

Use the private node's inspect-only predecessor and installed summaries.
Supply a fresh unsigned opening template and eight public candidate rows.
The output feeds testnet12_tb1_continuous_setup.py prepare-duty. No native
process, network operation, signature or custody file is opened here.
"""
import argparse
from hashlib import sha256
from pathlib import Path

import testnet12_tb1_continuous_setup as setup
import testnet12_tb1_isolated_holders as holders
import testnet12_tb1_isolated_rules as isolated
from testnet12_mad2_payments import canonical, document, private_directory, retained

require = holders.require


def opening(manifest, before, installed, predecessor, materials, *, seats, valid_from, exposure):
    """Construct unsigned private G1 inputs from the new genesis, never an earlier assignment."""
    tb = holders.tb
    generation = installed["tb1Generation"]
    rules = generation["rules"]
    isolated.compare(before, rules, installed)
    require(before["build"]["privateIntegrationConfig"] is True and before["shortCourtProfile"] is False
            and before["network"] == "devnet-1" and before["genesis"] != tb.GENESIS
            and rules["genesis"] == before["genesis"] and rules["prior_params"] == before["consensusParamsId"]
            and rules["prior_schedule"] == before["consensusScheduleId"]
            and before["recoveryDaa"] < rules["activation_daa"] <= tb.uint(valid_from)
            and all(before[k] == predecessor[k] for k in (
                "network", "genesis", "manifestSha256", "predecessorPlan", "premineTxid", "recoveryDaa",
                "capacityPolicy", "consensusParamsId", "consensusScheduleId",
            )), "different private predecessor or activation")
    tb.digest(predecessor["predecessorParamsId"], 32)
    require(set(materials) == set(range(8)) and len(seats) == 4 and len(set(seats)) == 4
            and all(type(i) is int and i in materials for i in seats) and tb.uint(exposure) > 0,
            "expected four opening seats from eight isolated candidates and positive exposure")
    roster, _ = holders.roster(manifest, before, {i: materials[i] for i in seats})
    context = tb.digest(before["genesis"], 64) + tb.digest(generation["id"], 64)
    suite = tb.hash_bytes("MISAKA/private/TB1/isolated-generation/suite/v1", context)
    execution = tb.hash_bytes("MISAKA/private/TB1/isolated-generation/EXEC/v1", context + suite)
    panel = tb.hash_bytes("MISAKA/private/TB1/PANEL/stake-ticket/full-replay/v1", bytes([0, 0, 0, 1]))
    # unsigned_seven binds ROLE to the successor descriptor and derives both clocks.
    start = tb.uint(valid_from + 16)
    return dict(ruleset=dict(baseConsensusParamsId=predecessor["predecessorParamsId"],
                             initialRecoveryActivationDaa=before["recoveryDaa"],
                             commonRolesActivationDaa=before["recoveryDaa"], stagePolicyId=before["capacityPolicy"]),
                stableAnchor=before["genesis"], validFromDaa=valid_from, deadlineExclusiveDaa=start,
                serviceFromDaa=start, exposureSompi=exposure, maxCandidates=3300, seats=roster, suite=suite.hex(),
                rounds=dict(EXEC=dict(freezePolicy=execution.hex()), PANEL=dict(freezePolicy=panel.hex())))


def assemble(template, manifest, trial, blue):
    trial = isolated.candidate_trial(trial)
    require(trial.get("service") == 316 and holders.tb.uint(trial["service"]) == 316,
            "expected a 316 DAA trial")
    required = {"manifest", "economics", "before", "installed", "predecessor", "proposal",
                "candidates", "archive", "payer", "limits"}
    require(required <= set(template) <= required | {"successors", "virtualDaa"}
            and holders.tb.uint(template.get("successors", 6)) == 6,
            "expected a fresh unsigned template with six successors")
    candidates = template["candidates"]
    require(len(candidates) == 8 and all(
        set(row) == {"bond", "root", "material", "port"} and type(row["bond"]) is int for row in candidates
    ), "expected eight public candidate rows before funding or delegation")
    rows = {row["bond"]: row for row in candidates}
    require(set(rows) == set(range(8)), "expected eight distinct bonds")
    roots = {i: Path(row["root"]) for i, row in rows.items()}
    require(len(set(roots.values())) == 8 and all(
        root.is_absolute() and root not in other.parents for root in roots.values() for other in roots.values()
    ), "expected distinct, unnested absolute Holder roots")
    before, installed = template["before"], template["installed"]
    proposal = template["proposal"]
    installed_rules = installed["tb1Generation"]["rules"]
    require(holders.tb.uint(installed_rules["activation_daa"]) <= holders.tb.uint(proposal["validFromDaa"]),
            "generation rules activate after the opening")
    rules = isolated.descriptor(before, sha256(manifest).hexdigest(), trial, installed_rules["activation_daa"])
    isolated.compare(before, rules, installed)
    materials = {i: row["material"] for i, row in rows.items()}
    proposal, role, duties = holders.unsigned_seven(
        manifest, before, installed, template["predecessor"], materials, proposal, trial, blue=blue,
    )
    holders.local_settings(manifest, installed, materials, {i: row["port"] for i, row in rows.items()},
                           **template["archive"])
    plan = dict(template, proposal=proposal, roleTermsHex=role.hex(), successors=6)
    capacity = setup.trial_capacity(plan, rows, roots, duties, split_ready=False)
    return plan, capacity


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("template", "trial", "out"):
        parser.add_argument("--"+name, type=Path, required=True)
    parser.add_argument("--blue", type=int, required=True, help="observed isolated opening Blue")
    args = parser.parse_args()
    template = document(setup.read(args.template))
    output = args.out.absolute()
    private_directory(output.parent)
    for candidate in template["candidates"]:
        root = Path(candidate["root"])
        require(not output.is_relative_to(root), "output overlaps Holder custody")
    plan, capacity = assemble(template, setup.read(Path(template["manifest"])),
                              document(setup.read(args.trial)), args.blue)
    raw = canonical(plan)
    retained(output, raw)
    print(canonical(dict(planSha256=sha256(raw).hexdigest(), initialSeats=4, candidates=8, successors=6,
                         isolated316=capacity, signingAuthorized=False, submitted=False, started=False)).decode())


if __name__ == "__main__":
    main()
