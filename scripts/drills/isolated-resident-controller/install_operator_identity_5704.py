"""Install a versioned 5704 readback/batch from exact predecessor bytes, without running any stage."""
import argparse
import ast
import json
import os
import tempfile
from pathlib import Path

from install_remaining_owner_drills import EV, contents, digest

PIN_SET = "f8e1690bd3516e0174eb93e41bc6eceb501d09c565616e9032661f11c8805389"


def assemble(pin_file):
    if digest(pin_file.read_bytes()) != PIN_SET:
        raise ValueError("unexpected 5704 predecessor manifest")
    pins = json.loads(pin_file.read_bytes())
    for filename, expected in pins.items():
        if digest((EV / filename).read_bytes()) != expected:
            raise ValueError("changed predecessor " + filename)
    files = {}
    lifecycle = "normal_owner_replacement_v6.py"
    files[lifecycle] = contents()[lifecycle]
    pins[lifecycle] = digest(files[lifecycle])

    def variant(old, new, changes):
        source = (EV / old).read_text()
        for find, replacement in changes.items():
            if find not in source:
                raise ValueError("missing predecessor binding " + find)
            source = source.replace(find, replacement)
        ast.parse(source)
        files[new] = source.encode()
        pins[new] = digest(files[new])

    plan = "prepare_replacement_pacing_5704_v2.py"
    retained = "check_retained_5704_v4"
    batch = "normal_retired_5704_batch_v4"
    variant("prepare_replacement_pacing_5704_v1.py", plan, {
        "from normal_owner_replacement_v5 import": "from normal_owner_replacement_v6 import",
    })
    variant("check_retained_5704_v3.py", retained + ".py", {
        "from normal_owner_replacement_v5 import": "from normal_owner_replacement_v6 import",
        "from normal_retired_5704_batch_v3 import": "from " + batch + " import",
    })
    variant("normal_retired_5704_batch_v3.py", batch + ".py", {
        "normal_owner_replacement_v5": lifecycle[:-3],
        pins["normal_owner_replacement_v5.py"]: pins[lifecycle],
        "prepare_replacement_pacing_5704_v1.py": plan,
        pins["prepare_replacement_pacing_5704_v1.py"]: pins[plan],
        "check_retained_5704_v3": retained,
    })
    # Preserve the predecessor's proof-tail requirement for owner0.
    variant("accept_owner0_5704_v1.py", "accept_owner0_5704_v2.py", {
        "import normal_owner_replacement_v5 as native": "import normal_owner_replacement_v6 as native",
        "    with native.normal_operation_locks(g.E):": """    with native.normal_operation_locks(g.E):
        import drive_5704_continuation_v3 as driver
        operation=g.read(driver.OP/'operation.json')
        if not (operation["status"]=="PASS" and operation["plan"]==g.ref(driver.PLAN/'advance-plan.json')
                and operation["review"]==g.ref(driver.REVIEW/'review.json') and operation["workerScope"]==g.ref(driver.SCOPE/'worker-scope.json')
                and operation["runtimeContext"]==ctx.c["runtimeContext"] and all(operation[k] is True for k in
                ("completedRequestedTarget","proofTailComplete","permitAbsent","floorParentAbsent"))):
            raise ValueError("owner0 native proof tail incomplete")
        tx=g.read(g.SUB)["transactionId"]
        proof=g.read(g.checked(operation["transactionProof"]))
        if not (tx in operation["includedTransactions"] and proof["completeProofTailByTransaction"].get(tx) is True
                and proof["ordinaryIntentIds"]==[tx] and [r["node"] for r in proof["fourNodeAcceptance"]]==[1,2,3,4]
                and all(r["transactions"][tx]["proofChild"] for r in proof["fourNodeAcceptance"])):
            raise ValueError("owner0 four-node proof child missing")""",
    })
    variant("drive_5704_continuation_v3.py", "drive_5704_continuation_v4.py", {
        "normal_retired_5704_batch_v3.py": batch + ".py",
        "from check_retained_5704_v3 import": "from " + retained + " import",
        "accept_owner0_5704_v1.py": "accept_owner0_5704_v2.py",
        # Existing owner0 scope and pacing plan are signed originals. Only new
        # owners use the new pacing reader through the new batch above.
    })
    return files, pins


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("predecessor_pins", type=Path)
    parser.add_argument("--install", action="store_true")
    args = parser.parse_args()
    files, pins = assemble(args.predecessor_pins)
    for name, raw in files.items():
        target = EV / name
        if target.is_symlink() or (target.exists() and target.read_bytes() != raw):
            raise ValueError("existing versioned helper differs: " + name)
    if args.install:
        for name, raw in files.items():
            target = EV / name
            if not target.exists():
                with tempfile.NamedTemporaryFile(dir=EV) as stage:
                    stage.write(raw)
                    stage.flush()
                    os.fsync(stage.fileno())
                    os.link(stage.name, target)
    print(json.dumps(pins, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
