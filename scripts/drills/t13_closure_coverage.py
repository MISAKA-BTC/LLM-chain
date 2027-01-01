"""Read-only crosswalk of the T13 recovery ledgers. Never awards a test pass."""
from collections import Counter
import json
from pathlib import Path
import re

from devnet_verification import IDS, SOURCE

DOCS = SOURCE.parents[1] / "maintenance"
# Fixed inventory. Account for out-of-scope items separately so a missing
# accepted row cannot be offset by an additional excluded row.
SOURCES = {"0001": (174, 40), "0009": (128, 3), "0010": (201, 43), "0012": (103, 3), "0018": (80, 5)}
NEW = {"実装確認", "要修正", "検証のみ", "承認・外部入力待ち"}
EXPECTED = {f"{group}{n:02d}" for group, count in zip("SCMR", (13, 4, 4, 78)) for n in range(1, count + 1)}


# Planning view only. The actual activation history and obligations must
# be checked on the fixed candidate before applying either exclusion.
CONDITIONAL = {
    "assignment": frozenset("R01 R02 R20 R21 R22 R23 R24 R25".split()),
    "gc2crt03": frozenset("R09 R10 R13 R14 R17 R26".split()),
}


def minimal_projection(current, *, assignment_absent=False, gc2crt03_absent=False):
    """Unknown, scheduled and inherited contracts all stay in scope."""
    excluded = set()
    for name, absent in (("assignment", assignment_absent), ("gc2crt03", gc2crt03_absent)):
        if absent is True:
            excluded.update(CONDITIONAL[name])
    if current.keys() != EXPECTED or excluded.intersection({"R30", "R05", "R19", "R63", "R66"}):
        raise ValueError("invalid launch scope")
    active = {row: status for row, status in current.items() if row not in excluded}
    return {"in_scope": len(active), "statuses": Counter(active.values()),
            "remaining": sorted(row for row, status in active.items() if status == "要修正"),
            "conditionally_deferred": sorted(excluded)}


def initial_mainnet_projection(current, path):
    """Separate scoped decisions from the full-contract ledger, without awarding a pass."""
    decisions = {}
    allowed = {"R30": "検証のみ", "R05": "承認・外部入力待ち"}
    for line in path.read_text(encoding="utf-8").splitlines():
        if not re.match(r"^\| [SMCR]\d\d \|", line):
            continue
        cells = [v.strip() for v in line.split("|")]
        row, status = cells[1:3]
        if (row not in allowed or row in decisions or current.get(row) != "要修正"
                or status not in ("要修正", allowed[row]) or len(cells) != 8 or not all(cells[1:-1])):
            raise ValueError(f"invalid initial scope decision for {row}")
        decisions[row] = status
    if decisions.keys() != allowed.keys():
        raise ValueError("incomplete initial scope decisions")
    view = minimal_projection({**current, **decisions}, assignment_absent=True, gc2crt03_absent=True)
    return {**view, "scoped_decisions": decisions}


def original_rows(path):
    """Keep the line number as well as the ID. A moved target breaks a handoff."""
    result = {}
    for n, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        if not re.match(r"^\|\s*`?00\d\d/", line):
            continue
        cells = line.split("|")
        label = cells[1].strip(" `")
        tags = set(re.findall("実装確認|実装残|接続待ち|仕様決定待ち|対象外", cells[-2]))
        if len(tags) != 1:
            raise ValueError(f"{path.name}:{n} ambiguous historical status")
        result[n] = (label, tags.pop())
    return result


def audit(docs=DOCS):
    originals = {}
    labels = set()
    for rfc in SOURCES:
        for n, (label, status) in original_rows(docs / f"t13-recovery-closure-{rfc}.md").items():
            if label in labels or not label.startswith(rfc + "/"):
                raise ValueError(f"duplicate or misplaced requirement {label}")
            labels.add(label)
            originals[rfc, n] = label, status
    restore = original_rows(docs / "t13-recovery-closure-matrix.md")
    if sorted(label[:4] for label, _ in restore.values()) != [f"{i:04d}" for i in range(1, 21)]:
        raise ValueError("expected exactly one restoration row per RFC")

    fixed = (docs / "t13-remaining-implementation-rows.md").read_text(encoding="utf-8").splitlines()
    current = {}
    parents = set()
    replacements = {}
    impacts = set()
    for line in (docs / "t13-implementation-finish92.md").read_text(encoding="utf-8").splitlines():
        if not re.match(r"^\| \[[SMCR]\d\d\]", line):
            continue
        cells = [v.strip() for v in line.split("|")]
        link = re.fullmatch(r"\[([SMCR]\d\d)\]\(t13-remaining-implementation-rows.md#L([1-9]\d*)\)", cells[1])
        if len(cells) != 12 or not link or not all(cells[1:-1]):
            raise ValueError(f"malformed implementation row {cells[1]}")
        row, n = link[1], int(link[2])
        if row in current or n > len(fixed) or not fixed[n - 1].startswith(f"| {row} |") or cells[4] not in NEW:
            raise ValueError(f"{row} duplicate ID, stale reference or missing status")
        current[row] = cells[4]
        parents.add(cells[3])
        affected = set(re.findall(r"\b[A-D]\d\d\b", cells[-2]))
        if not affected or affected.difference(IDS):
            raise ValueError(f"{row} missing or invalid test IDs")
        impacts.update(affected)
        if row.startswith("R"):
            target = re.fullmatch(r"\[(.+)\]\(t13-recovery-closure-(\d{4})\.md#L(\d+)\)", cells[2])
            if not target:
                raise ValueError(f"{row} missing recovery link")
            key = target[2], int(target[3])
            if key in replacements or key not in originals or originals[key][0] != target[1] or originals[key][1] == "対象外":
                raise ValueError(f"{row} duplicate, excluded or stale requirement {target[1]}")
            replacements[key] = cells[4]
    if current.keys() != EXPECTED or parents.difference(current) or impacts != set(IDS):
        raise ValueError("incomplete T13 coverage or missing parent")

    # Each R row replaces one historical decision. Never add the 99 rows
    # or the cross-cutting restoration table to the accepted denominator.
    totals = {rfc: Counter() for rfc in SOURCES}
    for key, (label, prior) in originals.items():
        status = replacements.get(key, prior)
        if status not in NEW and status != "対象外":
            raise ValueError(f"{label} unresolved historical row has no current reference")
        totals[key[0]][status] += 1
    for rfc, (accepted, excluded) in SOURCES.items():
        if totals[rfc]["対象外"] != excluded or sum(totals[rfc].values()) != accepted + excluded:
            raise ValueError(f"RFC {rfc} no longer matches the fixed inventory")
    return {"implementation": Counter(current.values()), "requirements": totals,
            "if_minimal_only_no_scheduled_or_inherited_contracts": minimal_projection(
                current, assignment_absent=True, gc2crt03_absent=True),
            "if_initial_mainnet_without_additional_contracts_or_obligations": initial_mainnet_projection(
                current, docs / "t13-implementation-finish92-mainnet.md"),
            "restoration": Counter(status for _, status in restore.values()), "test_ids": len(impacts)}


if __name__ == "__main__":
    print(json.dumps(audit(), ensure_ascii=False, indent=2))
