"""Review the T12 legacy audit roster. No signing, fee reservation or duty activation."""
import json
from pathlib import Path
import sys

from testnet12_income_window import digest64, require, same, uint, unique_object


def review(legacy, fleet, services, matches, repeat):
    require(len(fleet) in (3, 4) and all(same(v, fleet[0]) for v in fleet), "inconsistent peer samples")
    cp, bonds, rows = (fleet[0][k] for k in ("cp", "bonds", "rows"))
    operators, jobs = (legacy["legacyDuties"][k] for k in ("operators", "jobs"))
    require(set(bonds) == set(operators) and len(bonds) == 8
            and len({v["operatorId"] for v in bonds.values()}) == 8
            and all(digest64(v["operatorId"]) and v["status"] == "active"
                    and uint(v["collateralSompi"]) and v["collateralSompi"] > 0 for v in bonds.values()),
            "inactive, missing or overlapping operator IDs")
    require(cp["daa"] >= legacy["daa"] and digest64(cp["block"])
            and len(rows) == len(jobs) == 15 and {r["claimId"] for r in rows} == set(jobs), "different legacy cohort")
    common = set(bonds)
    for row in rows:
        key = row["claimId"]
        audit = row["capacityAudit"]
        eligible = {k for k, turns in operators.items() if turns.get(key) is True}
        require(row["tipBlock"] == cp["block"] and row["nowDaa"] == cp["nowDaa"]
                and row["phase"] == "receipt_licensed" and row["bond"] == jobs[key]["producer"]
                and audit["awaiting"] is True and same(audit["validReceipts"], 1)
                and audit["requiredReceipts"] == 2 and set(audit["additionalEligibleBonds"]) == eligible
                and len(audit["additionalEligibleBonds"]) == len(eligible), "changed duty or receipt")
        common &= eligible
    require(len(services) == len(matches) == len(repeat) == 4 and len(common) == 5, "incomplete roster")
    indices = {bond.split(":")[1] for bond in common}
    checked = mismatched = configured = separate = 0
    for unit, first, second in zip(services, matches, repeat, strict=True):
        require(set(first) == set(second) == {str(n) for n in unit["present"]} & indices,
                "missing ownership observation")
        for index, ok in first.items():
            require(type(ok) is bool and second[index] == ([index] if ok else []), "unresolved key identity")
            checked += 1
            mismatched += int(not ok)
            separate += int(ok and unit["active"] and unit.get("bond") is None)
        if unit["active"] and unit.get("bond") in common and unit["feeFlag"] and unit["keyFlag"]:
            configured += 1
    return dict(block=cp["block"], daa=cp["daa"], peers=len(fleet), activeOperators=len(bonds), claims=len(rows),
                commonCandidates=len(common), checkedFiles=checked, mismatches=mismatched,
                matchesOnActiveUnassignedNodes=separate, configuredEligibleCarriers=configured,
                independentCustodyVerified=False, signed=False)


if __name__ == "__main__":
    print(json.dumps(review(*(json.loads(Path(p).read_bytes(), object_pairs_hook=unique_object)
                              for p in sys.argv[1:])), sort_keys=True, indent=2))
