"""Prepare or append immutable GC2 bounded native read variants for the recovered fleet."""
import argparse
import ast
import json
import os
import tempfile

from install_retired_producer_drills import EV, HERE, digest


LIFECYCLE = "normal_owner_replacement_v3.py"
PLAN = "prepare_replacement_pacing_plan_v3.py"
BATCH = "normal_retired_replacement_batch_v1.py"
ENGINE = "advance_retired_producer_current_v1.py"
WORKERS = "advance_retired_producer_workers_v1.py"
PINS = {
    LIFECYCLE: "17e00d54426554ce07990215cb08208b6559cf7ac16e7b4e0e975bcdd86b613a",
    PLAN: "62f2ccb3b43f015964b09d50412af24cf172f48d8d05179e5c04bcc78bc1e65c",
    BATCH: "faf3deb3d16f2c09ae0e871ba55a3457d56d56be96aa19e4f9b16aea7ba562e1",
    ENGINE: "c65ff6341ffb61cba808e84c16ed3f52b237bb97fa70fa019654baa89acb99e1",
    WORKERS: "639c3ef6b6f78ca8963799a21256fa75b67ca2bad075691b976ed22b9d159f39",
}


def variant(source, replacements):
    raw = (EV / source).read_bytes()
    if digest(raw) != PINS[source]:
        raise ValueError("changed predecessor " + source)
    code = raw.decode()
    for old, new in replacements.items():
        if old not in code:
            raise ValueError("missing predecessor binding " + old)
        code = code.replace(old, new)
    ast.parse(code)
    return code.encode()


def contents():
    # Embed the reviewed reader into each versioned entry point so its caller's
    # existing digest binds the exact code used before and after a native mutation.
    reader = (HERE / "bounded_selected_history_v1.py").read_text()
    insert = {"from pathlib import Path\n": "from pathlib import Path\n\n" + reader + "\n"}
    life = "normal_owner_replacement_v4.py"
    plan = "prepare_replacement_pacing_plan_v4.py"
    engine = "advance_retired_producer_current_v2.py"
    workers = "advance_retired_producer_workers_v2.py"
    files = {}
    files[life] = variant(LIFECYCLE, {**insert,
        'p.call("getVirtualChainFromBlock",dict(startHash=submission["source"]["block"],includeAcceptedTransactionIds=True))':
            'selected_history(p.call,submission["source"]["block"],h["block"])',
        "p.call('getVirtualChainFromBlock',dict(startHash=sub['source']['block'],includeAcceptedTransactionIds=True))":
            "selected_history(p.call,sub['source']['block'],head['block'])",
    })
    files[plan] = variant(PLAN, {LIFECYCLE: life, PINS[LIFECYCLE]: digest(files[life])})
    proof = {**insert, "c['audit'].request(peer,'getVirtualChainFromBlock',{'startHash':p['parent']['block'],'includeAcceptedTransactionIds':True})":
        "selected_history(lambda *a: c['audit'].request(peer,*a),p['parent']['block'],final['checkpoint']['block'])"}
    files[engine] = variant(ENGINE, proof)
    files[workers] = variant(WORKERS, {**proof, ENGINE:engine, PINS[ENGINE]:digest(files[engine])})
    files["normal_retired_replacement_batch_v2.py"] = variant(BATCH, {
        LIFECYCLE[:-3]:life[:-3], PLAN:plan, WORKERS:workers})
    return files


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--install", action="store_true")
    args = parser.parse_args()
    files = contents()
    for name, raw in files.items():
        path = EV / name
        if path.is_symlink() or (path.exists() and path.read_bytes() != raw):
            raise ValueError("existing different helper at " + str(path))
    if args.install:
        for name, raw in files.items():
            path = EV / name
            if path.exists():
                continue
            with tempfile.NamedTemporaryFile(dir=EV) as stage:
                stage.write(raw)
                stage.flush()
                os.fsync(stage.fileno())
                os.link(stage.name, path)
    print(json.dumps({name:digest(raw) for name, raw in files.items()}, indent=2))


if __name__ == "__main__":
    main()
