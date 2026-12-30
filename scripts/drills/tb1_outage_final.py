"""Observe an existing isolated TB1 drill. Never start, sign, vote or stop a service.

Run after ordinary MAD2 adoption and offline removal of the four local ballot,
stop and resume key sets. With --worker-dirs the observer tracks published Original and Panel journals.
In legacy mode the controller waits for armed.json and writes a
fresh final.json (child, claim, marker, attempt) in the output directory.
The observer records sampled local absence and selected state, not proof of
absence elsewhere, actual replay computation or lack of operator intervention.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
import threading
import time

from misaka_wrpc_json import WsRpc
from paid_model_admission_fleet import pin, read_admission, read_classes, registration, verdict
from palw_fleet_pin import observe
from protected_claim_observation import hash64, require
from protected_registration_workflow import write_new
from t12_paid_final import _collect, collect_discovered, discovery_seconds
from t12_final_discovery import worker_files


def snapshot(peers, model, manifest):
    block = peers[0].call("getBlockDagInfo")["sink"]
    with ThreadPoolExecutor(4) as pool:
        fleet = pin(peers, block, manifest, map_peers=pool.map)
        cp = fleet["checkpoint"]
        now = max(fleet["nodes"][0]["virtualDaa"], cp["daa"] + 1)
        point = dict(block=block, daa=cp["daa"], virtualDaa=fleet["nodes"][0]["virtualDaa"], nowDaa=now)

        def read(peer):
            reg = registration(read_classes(peer, point), model, point)
            committee = read_admission(peer, "", point)
            admission = read_admission(peer, model, point)
            return dict(status=verdict(reg, admission, committee), admission=admission, committee=committee)

        rows = list(pool.map(read, peers))
        end = pin(peers, block, manifest, map_peers=pool.map)
    require(fleet["nodes"] == end["nodes"] and cp == end["checkpoint"], "unstable admission checkpoint")
    require(rows.count(rows[0]) == 4, "admission differs on the four peers")
    return dict(fleet=fleet, **rows[0])


def isolation(root):
    # Keys are never read. A dangling link, permission error or missing
    # custody directory cannot be interpreted as an offline seat.
    dirs = [root / f"node-{i}" / "keys" for i in range(1, 5)]
    ids = {(p.stat().st_dev, p.stat().st_ino) for p in dirs}
    require(len(ids) == 4, "shared BFT custody directory")
    for path in dirs:
        require(path.is_dir() and not path.is_symlink(), "invalid custody")
        require(not any(name.startswith("mad2-") for name in os.listdir(path)), "BFT custody still mounted")
    commands = subprocess.check_output(["ps", "-ax", "-o", "command="], text=True, timeout=3)
    flags = ("--t12-vote-hex64", "--t12-propose-hex64", "--t12-enroll-mad2", "mad2-ballot.seed",
             "mad2-stop.seed", "mad2-resume.seed", "testnet12_mad2", "mad2-voter")
    require(not any(f in commands for f in flags), "local BFT process visible")
    return sorted(ids)


def monitor(root, stop):
    initial, previous, count, gap = None, time.monotonic(), 0, 0
    while True:
        current = isolation(root)
        if initial is None:
            initial = current
        require(initial == current, "seat directories changed")
        now = time.monotonic()
        gap = max(gap, now - previous)
        require(gap <= 5, "BFT observation interrupted")
        count += 1
        previous = now
        if stop.wait(1):
            require(isolation(root) == initial, "custody changed at Final")
            return dict(samples=count + 1, maxGapSeconds=gap, custody=initial)


def profile(manifest, cfg):
    network, wire, digest, economics = cfg["profile"]
    flag, rules, rule_pin = cfg["extra"][:3]
    require(network == manifest["network"] == "devnet-1" and flag == "--tb1-generation-rules",
            "expected private generation profile")
    require(sha256(Path(wire).read_bytes()).hexdigest() == digest == manifest["manifestSha256"]
            and sha256(Path(rules).read_bytes()).hexdigest() == rule_pin == manifest["tb1Generation"]["inputSha256"],
            "genesis or calendar pin differs")
    from tb1_common_recovery_request import generation_rule_id
    ruleset = json.loads(Path(rules).read_bytes())
    require(manifest["tb1Generation"]["rules"] == ruleset
            and generation_rule_id(ruleset) == manifest["tb1Generation"]["id"], "calendar identity differs")
    require(manifest["build"]["sourceCommit"] == cfg["build"]["commit"] and manifest["build"]["privateIntegrationConfig"] is True
            and manifest["build"]["privateIntegrationClock"] is True, "different private build")
    require(ruleset["genesis"] == manifest["genesis"] and ruleset.get("receipt_calendar") is True
            and isinstance(ruleset.get("restart"), dict), "receipt calendar and restart windows required")
    return [wire, digest, economics, flag, rules, rule_pin]


def check_continuity(before, after, final, rechecked):
    require(before["status"] == after["status"] == "authorized", "paid admission required")
    for field in ("authority", "authorityEnrolled", "commonAdmissionActive"):
        require(before["committee"][field] == after["committee"][field], "committee changed")
    for field in ("effectiveAdmissionBlock", "effectiveAdmissionMarker", "effectiveAdmissionOpening", "latestProposal"):
        require(before["admission"]["model"][field] == after["admission"]["model"][field], "model authority changed")
    first = before["fleet"]
    require(first["checkpoint"] == rechecked["checkpoint"], "outage anchor detached")
    def identities(fleet):
        return [(n["peer"], n["importEpoch"], n["genesis"], n["params"], n["schedule"]) for n in fleet["nodes"]]
    require(all(identities(other) == identities(first) for other in (after["fleet"], final, rechecked)),
            "peer, profile or import epoch changed")


def run(root, model, output, fixture, timeout, *, workers=None):
    discovery_seconds(timeout, isolated=True, automatic=workers is not None)
    limit = time.monotonic() + timeout
    cfg = json.loads((root / "start.json").read_bytes())
    manifest = json.loads((root / "after.json").read_bytes())
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc("127.0.0.1", p[2], timeout=90))) for p in cfg["ports"][:4]]
        if fixture is None:
            return snapshot(peers, model, manifest)
        args = profile(manifest, cfg)
        output.mkdir(exist_ok=False)
        stop = threading.Event()
        watcher = stack.enter_context(ThreadPoolExecutor(1)).submit(monitor, root, stop)
        stack.callback(stop.set)
        isolation(root)
        before = snapshot(peers, model, manifest)
        require(before["status"] == "authorized", "must authorize before the outage")
        cp = before["fleet"]["checkpoint"]
        spec = dict(genesis=manifest["genesis"], args=args, model=model, beforeBlue=cp["blue"])
        target = output / "final.json"
        require(not os.path.lexists(target), "stale Final")
        write_new(output / "armed.json", before)
        def check():
            if watcher.done():
                watcher.result()
            require(time.monotonic() < limit, "no Final within observation window")

        if workers is not None:
            while True:
                check()
                require(not os.path.lexists(target), "manual target during discovery")
                files = worker_files(*workers)
                if files is not None:
                    break
                time.sleep(1)
            result = collect_discovered(peers, files, fixture, output / "chain", isolated=spec,
                                        until=limit, watch=check)
            require(worker_files(*workers) == files and not os.path.lexists(target), "worker handoff changed")
        else:
            while not target.exists():
                check()
                time.sleep(1)
            data = json.loads(target.read_bytes())
            result = _collect(peers, data["child"], data["claim"], data["marker"], data["attempt"],
                              fixture, output / "chain", None, spec)
        check()
        after = snapshot(peers, model, manifest)
        rechecked = observe(peers, cp["block"], include_selected_daa=True)
        check_continuity(before, after, result["fleet"], rechecked)
        check()
        stop.set()
        evidence = dict(localObservation=watcher.result(), before=before, after=after, paid=result,
                        scope="selected receipts and sampled local custody only")
        write_new(output / "observations.json", evidence)
        return evidence


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("model", type=hash64)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--fixture", type=Path)
    parser.add_argument("--timeout", type=int, default=7200)
    parser.add_argument("--worker-dirs", nargs=2, type=Path, metavar=("PRODUCER", "PANEL"))
    parser.add_argument("--registration", type=hash64)
    parser.add_argument("--reservation", type=hash64)
    parser.add_argument("--slot", type=int)
    opts = parser.parse_args()
    workers = None
    if any(v is not None for v in (opts.worker_dirs, opts.registration, opts.reservation, opts.slot)):
        require(opts.fixture and opts.worker_dirs and opts.registration and opts.reservation
                and opts.slot is not None and 0 <= opts.slot < 2**64, "incomplete worker settings")
        workers = (*opts.worker_dirs, opts.registration, opts.reservation, opts.slot)
    require(bool(opts.fixture) == bool(opts.output), "invalid watch options")
    print(json.dumps(run(opts.root, opts.model, opts.output, opts.fixture, opts.timeout, workers=workers)))
