"""Materialize the pinned Gen5 recovery readers and pacing entry points. No runtime operations."""
import argparse
import ast
import hashlib
import json
import os
from pathlib import Path
import tempfile

HERE = Path(__file__).resolve().parent
EV = Path("/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210")
PIN = {
    "prepare_replacement_cohort_config_locks_v6.py": "27f06e4e32097d915f321926970a9cbae95202da196b212d6786a4082814bfe4",
    "advance_same_claim_current_locks_v6.py": "b1cc4021f515e9dbd8a1845334d580581e604be8dc9dfc75cbb5bdf485afc11e",
    "prepare_native_worker_scope_locks_v6.py": "f5cb7f28d6b8a8c0cedde234b3c8c904fd4647a30624ea5ed7ab0ec7e64bc61e",
    "advance_same_claim_workers_locks_v9.py": "de26009d496b56076d970d58d8ea1305bd09e08148e419b06e752e72d2929845",
    "normal_replacement_batch_locks_v11.py": "6a73c181b748d42042e2af3ed22c6de8ff2cee70403e0b2a8ef163c5674d87e2",
}
OLD_OWNER = "restart_same_claim_cohort_locks_v6.py"
OLD_SHA = "522fa73e3ef744c0b398ba0700958f5847a850ffb2bdb674840a535a5f7cfc86"


def digest(raw):
    return hashlib.sha256(raw).hexdigest()


def changed(base, edits):
    raw = (EV / base).read_bytes()
    if digest(raw) != PIN[base]:
        raise ValueError("reviewed helper changed: " + base)
    code = raw.decode()
    for old, new in edits.items():
        if old not in code:
            raise ValueError("missing integration binding in " + base + ": " + old)
        code = code.replace(old, new)
    ast.parse(code)
    return code.encode()


def contents():
    own = ("retired_producer_runtime_v1.py", "owner0_reopen_lineage.py", "normal_owner_replacement_v3.py",
           "prepare_replacement_pacing_plan_v3.py")
    files = {name: (HERE / name).read_bytes() for name in own}
    owner = own[0]
    owner_sha = digest(files[owner])
    owner_edit = {OLD_OWNER: owner, OLD_SHA: owner_sha}
    config = "prepare_retired_producer_cohort_config_v1.py"
    scope = "prepare_retired_producer_worker_scope_v1.py"
    engine = "advance_retired_producer_current_v1.py"
    worker = "advance_retired_producer_workers_v1.py"
    config_source = "prepare_replacement_cohort_config_locks_v6.py"
    scope_source = "prepare_native_worker_scope_locks_v6.py"
    engine_source = "advance_same_claim_current_locks_v6.py"
    worker_source = "advance_same_claim_workers_locks_v9.py"
    files[config] = changed(config_source, {
        OLD_OWNER:owner,
        'if row.get("schema")!="same-claim-current-runtime-context-v1":':
            'if row.get("schema")!="same-claim-retired-source-runtime-context-v1":',
        'href=dict(path=str(HELPER),sha256=a.runtime_helper_sha256)':
            'need(a.runtime_helper_sha256=="'+owner_sha+'","retired recovery verifier changed");href=dict(path=str(HELPER),sha256=a.runtime_helper_sha256)',
        'if a.previous_config:\n        need(c.get("runtimeContext")':
            'need(a.previous_config is not None and ref(a.previous_config)==dict(path=str(EV/"continuation-replacement-config-v6-02.json"),sha256="39dd76f0a73ea8693351068e2e0ffc1e64c64cd5bd4690621392bf2455299aa7"),"original owner0 funding config required")\n    if a.previous_config:\n        need(c.get("runtimeContext")',
    })
    files[scope] = changed(scope_source, owner_edit)
    files[engine] = changed(engine_source, owner_edit)
    files[worker] = changed(worker_source, {
        scope_source:scope, PIN[scope_source]:digest(files[scope]), engine_source:engine, PIN[engine_source]:digest(files[engine])})
    files["normal_retired_replacement_batch_v1.py"] = changed("normal_replacement_batch_locks_v11.py", {
        "normal_owner_replacement_v2": "normal_owner_replacement_v3", scope_source:scope, worker_source:worker,
        'PACING_PLAN=EV/"prepare_replacement_pacing_plan.py"':'PACING_PLAN=EV/"prepare_replacement_pacing_plan_v3.py"',
        'remaining=all_steps[len(prior):]':'''remaining=all_steps[len(prior):]
    need(a.stage=="registrations" and len(prior)>=2, "owner0 repair and registration must already have actual acceptances")
    from normal_owner_replacement_v3 import ORIGINAL_FUNDING
    need(prior[0]==ORIGINAL_FUNDING and all(read(check_ref(r))["context"]==ref(ctx.path) for r in prior[1:]),
         "batch requires the original funding and the new context's owner0 registration")''',
    })
    return files


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--install", action="store_true", help="Append new files to the operation directory")
    args = parser.parse_args()
    files = contents()
    for name, raw in files.items():
        target = EV / name
        if target.is_symlink() or (target.exists() and target.read_bytes() != raw):
            raise ValueError("existing different helper: " + str(target))
    if args.install:
        for name, raw in files.items():
            target = EV / name
            if target.exists():
                continue
            with tempfile.NamedTemporaryFile(dir=EV) as stage:
                stage.write(raw)
                stage.flush()
                os.fsync(stage.fileno())
                os.link(stage.name, target)
    print(json.dumps({name:digest(raw) for name, raw in files.items()}, indent=2))


if __name__ == "__main__":
    main()
